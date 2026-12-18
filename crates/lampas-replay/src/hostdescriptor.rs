use ash::vk;
use lampas_frame::Capture;
use lampas_model::vulkan::HostWrite;

use crate::context::{
    BORDER_COLOR_FLOAT_CUSTOM_EXT, BORDER_COLOR_INT_CUSTOM_EXT, DeviceAddressRange, Extent2D,
    HostAddressRangeMut, ImageDescriptorInfo, ImageViewMinLodCreateInfo,
    ImageViewSampleWeightCreateInfo, ImageViewSlicedCreateInfo, Offset2D, ResourceDescriptorInfo,
    TexelBufferDescriptorInfo,
};
use crate::error::Error;
use crate::federation::Federation;
use crate::object::Scene;
use crate::sampler::SamplerBuild;

const RESOURCE_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_002;
const TEXEL_BUFFER_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_000;
const IMAGE_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_001;
const IMAGE_VIEW_MIN_LOD_CREATE_INFO: i32 = 1_000_391_001;
const IMAGE_VIEW_SLICED_CREATE_INFO: i32 = 1_000_418_001;
const IMAGE_VIEW_SAMPLE_WEIGHT_CREATE_INFO: i32 = 1_000_440_002;

pub fn apply_before(
    federation: &Federation,
    capture: &Capture,
    scene: &Scene,
    frame: u32,
) -> Result<(), Error> {
    for write in writes_before_frame(&capture.host_descriptor_writes, frame) {
        apply_one(federation, capture, scene, write)?;
    }
    Ok(())
}

pub fn strip_host_writes(capture: &Capture, frame: u32, writes: &mut Vec<HostWrite>) {
    let mut spans: std::collections::BTreeMap<lampas_core::ObjectId, Vec<(u64, u64)>> =
        std::collections::BTreeMap::new();
    for write in capture
        .host_descriptor_writes
        .iter()
        .filter(|write| write.frame_index <= frame)
    {
        for range in &write.ranges {
            let end = range.offset.saturating_add(range.size);
            if end > range.offset {
                spans
                    .entry(range.memory)
                    .or_default()
                    .push((range.offset, end));
            }
        }
    }
    if spans.is_empty() {
        return;
    }
    for ranges in spans.values_mut() {
        ranges.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
        for &(start, end) in ranges.iter() {
            match merged.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => merged.push((start, end)),
            }
        }
        *ranges = merged;
    }
    let mut kept = Vec::with_capacity(writes.len());
    for write in writes.drain(..) {
        let Some(ranges) = spans.get(&write.memory) else {
            kept.push(write);
            continue;
        };
        let write_end = write.memory_offset.saturating_add(write.data.len() as u64);
        let mut cursor = write.memory_offset;
        let mut pieces = Vec::new();
        for &(start, end) in ranges {
            if end <= cursor {
                continue;
            }
            if start >= write_end {
                break;
            }
            if start > cursor {
                pieces.push((cursor, start.min(write_end)));
            }
            cursor = cursor.max(end);
            if cursor >= write_end {
                break;
            }
        }
        if cursor < write_end {
            pieces.push((cursor, write_end));
        }
        if pieces.len() == 1 && pieces[0].0 == write.memory_offset && pieces[0].1 == write_end {
            kept.push(write);
            continue;
        }
        for (start, end) in pieces {
            if end <= start {
                continue;
            }
            let shift = start - write.memory_offset;
            let data_start = usize::try_from(shift).expect("host write shift fits usize");
            let data_end =
                usize::try_from(shift + (end - start)).expect("host write end fits usize");
            let mut piece = write.clone();
            piece.offset = piece.offset.saturating_add(shift);
            piece.memory_offset = start;
            piece.data = write.data[data_start..data_end].to_vec();
            kept.push(piece);
        }
    }
    *writes = kept;
}

pub fn frame_writes(
    writes: &[lampas_model::vulkan::HostDescriptorWrite],
    frame: u32,
) -> Vec<&lampas_model::vulkan::HostDescriptorWrite> {
    let mut selected: Vec<_> = writes
        .iter()
        .filter(|write| write.frame_index == frame)
        .collect();
    selected.sort_by_key(|write| write.sequence);
    selected
}

fn writes_before_frame(
    writes: &[lampas_model::vulkan::HostDescriptorWrite],
    frame: u32,
) -> Vec<&lampas_model::vulkan::HostDescriptorWrite> {
    let mut selected: Vec<_> = writes
        .iter()
        .filter(|write| write.frame_index < frame)
        .collect();
    selected.sort_by_key(|write| (write.frame_index, write.sequence));
    selected
}

fn apply_sampler_one(
    federation: &Federation,
    capture: &Capture,
    scene: &Scene,
    write: &lampas_model::vulkan::HostDescriptorWrite,
) -> Result<(), Error> {
    if !write.resources.is_empty()
        || write.samplers.len() != write.ranges.len()
        || write.ranges.is_empty()
    {
        return Err(Error::UnsupportedCommand(
            "descriptor heap sampler write shape",
        ));
    }
    let context = federation.object_realm(capture, write.ranges[0].memory)?;
    let call = context
        .optional
        .write_sampler_descriptors
        .ok_or(Error::MissingExtension("VK_EXT_descriptor_heap"))?;
    let mut builds = Vec::with_capacity(write.samplers.len());
    for sampler in &write.samplers {
        if sampler.ycbcr_conversion.is_some() {
            return Err(Error::UnsupportedCapture(
                "vkWriteSamplerDescriptorsEXT carried a YCbCr sampler, which the device cannot accept in a sampler heap"
                    .to_owned(),
            ));
        }
        let implicit_index = if sampler.custom_border_color_index.is_none()
            && matches!(
                sampler.border_color,
                BORDER_COLOR_FLOAT_CUSTOM_EXT | BORDER_COLOR_INT_CUSTOM_EXT
            ) {
            sampler
                .custom_border_color
                .as_ref()
                .map(|color| context.private_custom_border_color_index(color))
                .transpose()?
        } else {
            None
        };
        builds.push(SamplerBuild::build(
            sampler,
            |id| scene.ycbcr_conversions.get(&id).copied(),
            implicit_index,
        )?);
    }
    let infos: Vec<vk::SamplerCreateInfo<'static>> =
        builds.iter().map(|build| *build.info()).collect();
    let mut mapped: std::collections::BTreeMap<
        lampas_core::ObjectId,
        (*mut std::ffi::c_void, u64),
    > = std::collections::BTreeMap::new();
    let mut mapped_order = Vec::new();
    let result = (|| -> Result<(), Error> {
        let mut host_ranges = Vec::with_capacity(write.ranges.len());
        for range in &write.ranges {
            if !std::ptr::eq(federation.object_realm(capture, range.memory)?, context) {
                return Err(Error::UnsupportedCommand(
                    "descriptor heap sampler write spans several devices",
                ));
            }
            let memory = scene.memory(range.memory)?;
            let size = scene.memory_size(range.memory)?;
            if range.offset.saturating_add(range.size) > size {
                return Err(Error::UnsupportedCommand(
                    "descriptor heap sampler write range exceeds captured memory",
                ));
            }
            let pointer = match mapped.get(&range.memory) {
                Some((pointer, _)) => *pointer,
                None => {
                    let pointer = unsafe {
                        context
                            .device
                            .map_memory(memory, 0, size.max(1), vk::MemoryMapFlags::empty())
                            .map_err(|source| Error::Vulkan {
                                call: "vkMapMemory",
                                source,
                            })?
                    };
                    mapped.insert(range.memory, (pointer, size));
                    mapped_order.push(range.memory);
                    pointer
                }
            };
            host_ranges.push(HostAddressRangeMut {
                address: unsafe { pointer.add(range.offset as usize) },
                size: range.size as usize,
            });
        }
        let status = unsafe {
            call(
                context.device.handle(),
                infos.len() as u32,
                infos.as_ptr(),
                host_ranges.as_ptr(),
            )
        };
        if status != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkWriteSamplerDescriptorsEXT",
                source: status,
            });
        }
        Ok(())
    })();
    for memory in mapped_order {
        if mapped.remove(&memory).is_some()
            && let Ok(handle) = scene.memory(memory)
        {
            unsafe { context.device.unmap_memory(handle) };
        }
    }
    result
}

pub fn apply_one(
    federation: &Federation,
    capture: &Capture,
    scene: &Scene,
    write: &lampas_model::vulkan::HostDescriptorWrite,
) -> Result<(), Error> {
    if !write.samplers.is_empty() {
        return apply_sampler_one(federation, capture, scene, write);
    }
    if write.resources.len() != write.ranges.len() || write.resources.is_empty() {
        return Err(Error::UnsupportedCommand("descriptor heap write shape"));
    }
    let context = federation.object_realm(capture, write.ranges[0].memory)?;
    let call = context
        .optional
        .write_resource_descriptors
        .ok_or(Error::MissingExtension("VK_EXT_descriptor_heap"))?;
    let mut mapped: std::collections::BTreeMap<
        lampas_core::ObjectId,
        (*mut std::ffi::c_void, u64),
    > = std::collections::BTreeMap::new();
    let mut mapped_order = Vec::new();
    let result = (|| -> Result<(), Error> {
        let mut host_ranges = Vec::with_capacity(write.ranges.len());
        for range in &write.ranges {
            if !std::ptr::eq(federation.object_realm(capture, range.memory)?, context) {
                return Err(Error::UnsupportedCommand(
                    "descriptor heap write spans several devices",
                ));
            }
            let memory = scene.memory(range.memory)?;
            let size = scene.memory_size(range.memory)?;
            if range.offset.saturating_add(range.size) > size {
                return Err(Error::UnsupportedCommand(
                    "descriptor heap write range exceeds captured memory",
                ));
            }
            let pointer = match mapped.get(&range.memory) {
                Some((pointer, _)) => *pointer,
                None => {
                    let pointer = unsafe {
                        context
                            .device
                            .map_memory(memory, 0, size.max(1), vk::MemoryMapFlags::empty())
                            .map_err(|source| Error::Vulkan {
                                call: "vkMapMemory",
                                source,
                            })?
                    };
                    mapped.insert(range.memory, (pointer, size));
                    mapped_order.push(range.memory);
                    pointer
                }
            };
            host_ranges.push(HostAddressRangeMut {
                address: unsafe { pointer.add(range.offset as usize) },
                size: range.size as usize,
            });
        }
        let mut device_ranges = Vec::with_capacity(write.resources.len());
        let mut texel_infos = Vec::new();
        let mut views = Vec::new();
        let mut image_layouts = Vec::new();
        let mut view_usages = Vec::new();
        let mut view_min_lods = Vec::new();
        let mut view_slices = Vec::new();
        let mut view_ycbcr = Vec::new();
        let mut view_sample_weight = Vec::new();
        let mut tensor_infos = Vec::new();
        enum ResourceRef {
            Range(usize),
            Texel(usize),
            Image(usize),
            Tensor(usize),
        }
        let mut references = Vec::with_capacity(write.resources.len());
        for resource in &write.resources {
            let object = match resource {
                lampas_model::vulkan::ResourceDescriptor::Buffer { buffer, .. } => *buffer,
                lampas_model::vulkan::ResourceDescriptor::Image { image, .. } => *image,
                lampas_model::vulkan::ResourceDescriptor::AccelerationStructure {
                    structure,
                    ..
                } => *structure,
                lampas_model::vulkan::ResourceDescriptor::Tensor { tensor, .. } => *tensor,
            };
            if !std::ptr::eq(federation.object_realm(capture, object)?, context) {
                return Err(Error::UnsupportedCommand(
                    "descriptor heap write spans several devices",
                ));
            }
            match resource {
                lampas_model::vulkan::ResourceDescriptor::Buffer {
                    buffer,
                    offset,
                    size,
                    descriptor_type,
                    format,
                } => {
                    let range = DeviceAddressRange {
                        address: scene.buffer_address(*buffer)? + offset,
                        size: *size,
                    };
                    let kind = vk::DescriptorType::from_raw(*descriptor_type as i32);
                    if matches!(
                        kind,
                        vk::DescriptorType::UNIFORM_TEXEL_BUFFER
                            | vk::DescriptorType::STORAGE_TEXEL_BUFFER
                    ) {
                        references.push(ResourceRef::Texel(texel_infos.len()));
                        texel_infos.push(TexelBufferDescriptorInfo {
                            s_type: TEXEL_BUFFER_DESCRIPTOR_INFO_EXT,
                            p_next: std::ptr::null(),
                            format: *format as i32,
                            address_range: range,
                        });
                    } else {
                        references.push(ResourceRef::Range(device_ranges.len()));
                        device_ranges.push(range);
                    }
                }
                lampas_model::vulkan::ResourceDescriptor::AccelerationStructure {
                    structure,
                    size,
                    ..
                } => {
                    references.push(ResourceRef::Range(device_ranges.len()));
                    device_ranges.push(DeviceAddressRange {
                        address: scene.acceleration_structure(*structure)?.address,
                        size: *size,
                    });
                }
                lampas_model::vulkan::ResourceDescriptor::Tensor {
                    tensor,
                    flags,
                    format,
                    ..
                } => {
                    references.push(ResourceRef::Tensor(tensor_infos.len()));
                    tensor_infos.push(
                        lampas_model::vulkan::tensor::TensorViewCreateInfoArm {
                            s_type: lampas_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_VIEW_CREATE_INFO_ARM,
                            p_next: std::ptr::null(),
                            flags: *flags,
                            tensor: scene.tensor(*tensor)?,
                            format: *format as i32,
                        },
                    );
                }
                lampas_model::vulkan::ResourceDescriptor::Image {
                    image,
                    flags,
                    view_type,
                    format,
                    components,
                    subresource,
                    usage,
                    min_lod,
                    slice,
                    ycbcr_conversion,
                    astc_decode,
                    sample_weight,
                    layout,
                    ..
                } => {
                    let view_format = scene.image_view_format(*image, *format, *astc_decode)?;
                    views.push(
                        vk::ImageViewCreateInfo::default()
                            .flags(vk::ImageViewCreateFlags::from_raw(*flags))
                            .image(scene.image(*image)?)
                            .view_type(vk::ImageViewType::from_raw(*view_type as i32))
                            .format(view_format)
                            .components(vk::ComponentMapping {
                                r: vk::ComponentSwizzle::from_raw(components[0]),
                                g: vk::ComponentSwizzle::from_raw(components[1]),
                                b: vk::ComponentSwizzle::from_raw(components[2]),
                                a: vk::ComponentSwizzle::from_raw(components[3]),
                            })
                            .subresource_range(vk::ImageSubresourceRange {
                                aspect_mask: vk::ImageAspectFlags::from_raw(subresource.aspect),
                                base_mip_level: subresource.base_mip_level,
                                level_count: subresource.level_count,
                                base_array_layer: subresource.base_array_layer,
                                layer_count: subresource.layer_count,
                            }),
                    );
                    view_usages.push(*usage);
                    view_min_lods.push(*min_lod);
                    view_slices.push(*slice);
                    view_ycbcr.push(*ycbcr_conversion);
                    view_sample_weight.push(*sample_weight);
                    image_layouts.push(*layout as i32);
                    references.push(ResourceRef::Image(views.len() - 1));
                }
            }
        }
        let mut usage_infos = Vec::new();
        let mut usage_refs = Vec::with_capacity(views.len());
        for usage in view_usages {
            if usage == 0 {
                usage_refs.push(None);
            } else {
                usage_refs.push(Some(usage_infos.len()));
                usage_infos.push(
                    vk::ImageViewUsageCreateInfo::default()
                        .usage(vk::ImageUsageFlags::from_raw(usage)),
                );
            }
        }
        let mut min_lod_infos = Vec::new();
        let mut min_lod_refs = Vec::with_capacity(views.len());
        for min_lod in view_min_lods {
            if let Some(bits) = min_lod {
                min_lod_refs.push(Some(min_lod_infos.len()));
                min_lod_infos.push(ImageViewMinLodCreateInfo {
                    s_type: IMAGE_VIEW_MIN_LOD_CREATE_INFO,
                    p_next: std::ptr::null(),
                    min_lod: f32::from_bits(bits),
                });
            } else {
                min_lod_refs.push(None);
            }
        }
        let mut slice_infos = Vec::new();
        let mut slice_refs = Vec::with_capacity(views.len());
        for slice in view_slices {
            if let Some((offset, count)) = slice {
                slice_refs.push(Some(slice_infos.len()));
                slice_infos.push(ImageViewSlicedCreateInfo {
                    s_type: IMAGE_VIEW_SLICED_CREATE_INFO,
                    p_next: std::ptr::null(),
                    slice_offset: offset,
                    slice_count: count,
                });
            } else {
                slice_refs.push(None);
            }
        }
        let mut ycbcr_infos = Vec::new();
        let mut ycbcr_refs = Vec::with_capacity(views.len());
        for id in view_ycbcr {
            if let Some(id) = id {
                let handle = *scene
                    .ycbcr_conversions
                    .get(&id)
                    .ok_or(Error::MissingObject(id.raw()))?;
                ycbcr_refs.push(Some(ycbcr_infos.len()));
                ycbcr_infos.push(vk::SamplerYcbcrConversionInfo::default().conversion(handle));
            } else {
                ycbcr_refs.push(None);
            }
        }
        let mut sample_infos = Vec::new();
        let mut sample_refs = Vec::with_capacity(views.len());
        for weight in view_sample_weight {
            if let Some((x, y, width, height, phases)) = weight {
                sample_refs.push(Some(sample_infos.len()));
                sample_infos.push(ImageViewSampleWeightCreateInfo {
                    s_type: IMAGE_VIEW_SAMPLE_WEIGHT_CREATE_INFO,
                    p_next: std::ptr::null(),
                    filter_center: Offset2D { x, y },
                    filter_size: Extent2D { width, height },
                    num_phases: phases,
                });
            } else {
                sample_refs.push(None);
            }
        }
        for (index, view) in views.iter_mut().enumerate() {
            let sample = sample_refs[index]
                .map(|index| &sample_infos[index] as *const ImageViewSampleWeightCreateInfo)
                .map_or(std::ptr::null(), |pointer| pointer.cast());
            if let Some(ycbcr) = ycbcr_refs[index] {
                ycbcr_infos[ycbcr].p_next = sample;
            }
            let ycbcr = ycbcr_refs[index]
                .map(|index| &ycbcr_infos[index] as *const vk::SamplerYcbcrConversionInfo)
                .map_or(sample, |pointer| pointer.cast());
            if let Some(slice) = slice_refs[index] {
                slice_infos[slice].p_next = ycbcr;
            }
            let slice = slice_refs[index]
                .map(|index| &slice_infos[index] as *const ImageViewSlicedCreateInfo)
                .map_or(ycbcr, |pointer| pointer.cast());
            if let Some(min_lod) = min_lod_refs[index] {
                min_lod_infos[min_lod].p_next = slice;
                let min_lod = &min_lod_infos[min_lod] as *const _ as *const std::ffi::c_void;
                if let Some(usage) = usage_refs[index] {
                    usage_infos[usage].p_next = min_lod;
                    view.p_next = &usage_infos[usage] as *const _ as *const std::ffi::c_void;
                } else {
                    view.p_next = min_lod;
                }
            } else if let Some(usage) = usage_refs[index] {
                usage_infos[usage].p_next = slice;
                view.p_next = &usage_infos[usage] as *const _ as *const std::ffi::c_void;
            } else {
                view.p_next = slice;
            }
        }
        let image_infos: Vec<ImageDescriptorInfo> = views
            .iter()
            .zip(&image_layouts)
            .map(|(view, layout)| ImageDescriptorInfo {
                s_type: IMAGE_DESCRIPTOR_INFO_EXT,
                p_next: std::ptr::null(),
                view: (view as *const vk::ImageViewCreateInfo<'_>).cast(),
                layout: *layout,
            })
            .collect();
        let infos: Vec<ResourceDescriptorInfo> = write
            .resources
            .iter()
            .zip(references)
            .map(|(resource, reference)| ResourceDescriptorInfo {
                s_type: RESOURCE_DESCRIPTOR_INFO_EXT,
                p_next: std::ptr::null(),
                descriptor_type: match resource {
                    lampas_model::vulkan::ResourceDescriptor::Buffer {
                        descriptor_type, ..
                    }
                    | lampas_model::vulkan::ResourceDescriptor::Image {
                        descriptor_type, ..
                    }
                    | lampas_model::vulkan::ResourceDescriptor::AccelerationStructure {
                        descriptor_type,
                        ..
                    }
                    | lampas_model::vulkan::ResourceDescriptor::Tensor {
                        descriptor_type, ..
                    } => *descriptor_type as i32,
                },
                data: match reference {
                    ResourceRef::Range(index) => {
                        (&device_ranges[index] as *const DeviceAddressRange).cast()
                    }
                    ResourceRef::Texel(index) => {
                        (&texel_infos[index] as *const TexelBufferDescriptorInfo).cast()
                    }
                    ResourceRef::Image(index) => {
                        (&image_infos[index] as *const ImageDescriptorInfo).cast()
                    }
                    ResourceRef::Tensor(index) => (&tensor_infos[index]
                        as *const lampas_model::vulkan::tensor::TensorViewCreateInfoArm)
                        .cast(),
                },
            })
            .collect();
        let status = unsafe {
            call(
                context.device.handle(),
                infos.len() as u32,
                infos.as_ptr(),
                host_ranges.as_ptr(),
            )
        };
        if status != vk::Result::SUCCESS {
            return Err(Error::Vulkan {
                call: "vkWriteResourceDescriptorsEXT",
                source: status,
            });
        }
        Ok(())
    })();
    for memory in mapped_order {
        if let Some((pointer, _)) = mapped.remove(&memory) {
            let _ = pointer;
            if let Ok(handle) = scene.memory(memory) {
                unsafe { context.device.unmap_memory(handle) };
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_core::{GraphicsApi, ObjectId};
    use lampas_model::vulkan::{HostDescriptorRange, HostDescriptorWrite};

    fn host_write(memory: ObjectId, offset: u64, data: Vec<u8>) -> HostWrite {
        HostWrite {
            sequence: 1,
            frame_index: 1,
            resource: memory,
            offset,
            memory,
            memory_offset: offset,
            data,
        }
    }

    fn descriptor_write(
        memory: ObjectId,
        frame_index: u32,
        spans: &[(u64, u64)],
    ) -> HostDescriptorWrite {
        HostDescriptorWrite {
            sequence: u64::from(frame_index),
            frame_index,
            resources: Vec::new(),
            samplers: Vec::new(),
            ranges: spans
                .iter()
                .map(|&(offset, size)| HostDescriptorRange {
                    memory,
                    offset,
                    size,
                })
                .collect(),
        }
    }

    #[test]
    fn descriptor_heap_writes_mask_raw_host_writes_up_to_the_frame() {
        let memory = ObjectId::from_raw(17);
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        capture
            .host_descriptor_writes
            .push(descriptor_write(memory, 1, &[(0, 16), (16, 16)]));
        capture
            .host_descriptor_writes
            .push(descriptor_write(memory, 2, &[(64, 16)]));
        let mut writes = vec![
            host_write(memory, 2, vec![1; 23]),
            host_write(memory, 0, (0..64).collect()),
            host_write(memory, 64, vec![9; 8]),
        ];
        strip_host_writes(&capture, 1, &mut writes);
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0].memory_offset, 32);
        assert_eq!(writes[0].data, (32..64).collect::<Vec<u8>>());
        assert_eq!(writes[1].memory_offset, 64);
        assert_eq!(writes[1].data, vec![9; 8]);
        let mut uncovered = vec![host_write(memory, 64, vec![9; 8])];
        strip_host_writes(&capture, 1, &mut uncovered);
        assert_eq!(uncovered.len(), 1);
        let mut covered = vec![host_write(memory, 2, vec![1; 23])];
        strip_host_writes(&capture, 1, &mut covered);
        assert!(covered.is_empty());
    }
}
