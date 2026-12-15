use ash::vk;
use lampas_frame::Capture;

use crate::context::{
    BORDER_COLOR_FLOAT_CUSTOM_EXT, BORDER_COLOR_INT_CUSTOM_EXT, DeviceAddressRange, Extent2D,
    HostAddressRangeMut, ImageDescriptorInfo, ImageViewAstcDecodeMode, ImageViewMinLodCreateInfo,
    ImageViewSampleWeightCreateInfo, ImageViewSlicedCreateInfo, Offset2D, ResourceDescriptorInfo,
    SAMPLER_CUSTOM_BORDER_COLOR_INDEX_CREATE_INFO_EXT, SamplerCustomBorderColorIndexCreateInfo,
    TexelBufferDescriptorInfo,
};
use crate::error::Error;
use crate::federation::Federation;
use crate::object::Scene;

const RESOURCE_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_002;
const TEXEL_BUFFER_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_000;
const IMAGE_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_001;
const IMAGE_VIEW_MIN_LOD_CREATE_INFO: i32 = 1_000_391_001;
const IMAGE_VIEW_SLICED_CREATE_INFO: i32 = 1_000_418_001;
const IMAGE_VIEW_ASTC_DECODE_MODE: i32 = 1_000_067_000;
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

fn sampler_base(sampler: &lampas_model::vulkan::Sampler) -> vk::SamplerCreateInfo<'static> {
    vk::SamplerCreateInfo::default()
        .mag_filter(vk::Filter::from_raw(sampler.mag_filter as i32))
        .min_filter(vk::Filter::from_raw(sampler.min_filter as i32))
        .mipmap_mode(vk::SamplerMipmapMode::from_raw(sampler.mipmap_mode as i32))
        .address_mode_u(vk::SamplerAddressMode::from_raw(sampler.address_u as i32))
        .address_mode_v(vk::SamplerAddressMode::from_raw(sampler.address_v as i32))
        .address_mode_w(vk::SamplerAddressMode::from_raw(sampler.address_w as i32))
        .anisotropy_enable(sampler.anisotropy_enable)
        .max_anisotropy(sampler.anisotropy.max(1.0))
        .compare_enable(sampler.compare_enable)
        .compare_op(vk::CompareOp::from_raw(sampler.compare as i32))
        .mip_lod_bias(sampler.mip_lod_bias)
        .min_lod(sampler.min_lod)
        .max_lod(sampler.max_lod)
        .border_color(vk::BorderColor::from_raw(sampler.border_color as i32))
        .unnormalized_coordinates(sampler.unnormalized)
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
    for sampler in &write.samplers {
        if sampler.ycbcr_conversion.is_some() {
            return Err(Error::UnsupportedCapture(
                "vkWriteSamplerDescriptorsEXT carried a YCbCr sampler, which the device cannot accept in a sampler heap"
                    .to_owned(),
            ));
        }
    }
    let mut custom = Vec::with_capacity(write.samplers.len());
    let mut index_info = Vec::with_capacity(write.samplers.len());
    let mut reduction = Vec::with_capacity(write.samplers.len());
    let mut plans = Vec::with_capacity(write.samplers.len());
    for sampler in &write.samplers {
        let custom_position = sampler.custom_border_color.as_ref().map(|color| {
            let position = custom.len();
            let mut info = vk::SamplerCustomBorderColorCreateInfoEXT::default()
                .custom_border_color(vk::ClearColorValue {
                    uint32: color.color,
                })
                .format(vk::Format::from_raw(color.format as i32));
            info.p_next = std::ptr::null();
            custom.push(info);
            position
        });
        let index_position = match sampler.custom_border_color_index {
            Some(index) => {
                if let Some(color) = sampler.custom_border_color.as_ref()
                    && matches!(
                        sampler.border_color,
                        BORDER_COLOR_FLOAT_CUSTOM_EXT | BORDER_COLOR_INT_CUSTOM_EXT
                    )
                {
                    context.ensure_custom_border_color(index, color)?;
                }
                let position = index_info.len();
                index_info.push(SamplerCustomBorderColorIndexCreateInfo {
                    s_type: SAMPLER_CUSTOM_BORDER_COLOR_INDEX_CREATE_INFO_EXT,
                    p_next: std::ptr::null(),
                    index,
                });
                Some(position)
            }
            None => None,
        };
        let reduction_position = sampler.reduction_mode.map(|mode| {
            let position = reduction.len();
            reduction.push(
                vk::SamplerReductionModeCreateInfo::default()
                    .reduction_mode(vk::SamplerReductionMode::from_raw(mode as i32)),
            );
            position
        });
        plans.push((custom_position, index_position, reduction_position));
    }
    let mut infos: Vec<vk::SamplerCreateInfo<'static>> =
        write.samplers.iter().map(sampler_base).collect();
    for (sampler, (custom_position, index_position, reduction_position)) in
        infos.iter_mut().zip(plans)
    {
        let mut next: *const std::ffi::c_void = std::ptr::null();
        if let Some(position) = reduction_position {
            reduction[position].p_next = next;
            next = (&reduction[position] as *const vk::SamplerReductionModeCreateInfo).cast();
        }
        if let Some(position) = index_position {
            index_info[position].p_next = next;
            next = (&index_info[position] as *const SamplerCustomBorderColorIndexCreateInfo).cast();
        }
        if let Some(position) = custom_position {
            custom[position].p_next = next;
            next = (&custom[position] as *const vk::SamplerCustomBorderColorCreateInfoEXT).cast();
        }
        sampler.p_next = next;
    }
    let mut mapped = Vec::with_capacity(write.ranges.len());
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
            let pointer = unsafe {
                context
                    .device
                    .map_memory(memory, 0, size.max(1), vk::MemoryMapFlags::empty())
                    .map_err(|source| Error::Vulkan {
                        call: "vkMapMemory",
                        source,
                    })?
            };
            mapped.push(memory);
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
    for memory in mapped {
        unsafe { context.device.unmap_memory(memory) };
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
    let mut mapped = Vec::with_capacity(write.ranges.len());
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
            let pointer = unsafe {
                context
                    .device
                    .map_memory(memory, 0, size.max(1), vk::MemoryMapFlags::empty())
                    .map_err(|source| Error::Vulkan {
                        call: "vkMapMemory",
                        source,
                    })?
            };
            mapped.push(memory);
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
        let mut view_astc = Vec::new();
        let mut view_sample_weight = Vec::new();
        enum ResourceRef {
            Range(usize),
            Texel(usize),
            Image(usize),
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
                    views.push(
                        vk::ImageViewCreateInfo::default()
                            .flags(vk::ImageViewCreateFlags::from_raw(*flags))
                            .image(scene.image(*image)?)
                            .view_type(vk::ImageViewType::from_raw(*view_type as i32))
                            .format(vk::Format::from_raw(*format as i32))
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
                    view_astc.push(*astc_decode);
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
        let mut astc_infos = Vec::new();
        let mut astc_refs = Vec::with_capacity(views.len());
        for mode in view_astc {
            if let Some(mode) = mode {
                astc_refs.push(Some(astc_infos.len()));
                astc_infos.push(ImageViewAstcDecodeMode {
                    s_type: IMAGE_VIEW_ASTC_DECODE_MODE,
                    p_next: std::ptr::null(),
                    decode_mode: mode as i32,
                });
            } else {
                astc_refs.push(None);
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
            if let Some(astc) = astc_refs[index] {
                astc_infos[astc].p_next = sample;
            }
            let astc = astc_refs[index]
                .map(|index| &astc_infos[index] as *const ImageViewAstcDecodeMode)
                .map_or(sample, |pointer| pointer.cast());
            if let Some(ycbcr) = ycbcr_refs[index] {
                ycbcr_infos[ycbcr].p_next = astc;
            }
            let ycbcr = ycbcr_refs[index]
                .map(|index| &ycbcr_infos[index] as *const vk::SamplerYcbcrConversionInfo)
                .map_or(astc, |pointer| pointer.cast());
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
                    } => *descriptor_type as i32,
                },
                data: match reference {
                    ResourceRef::Range(index) => &device_ranges[index],
                    ResourceRef::Texel(index) => {
                        (&texel_infos[index] as *const TexelBufferDescriptorInfo).cast()
                    }
                    ResourceRef::Image(index) => {
                        (&image_infos[index] as *const ImageDescriptorInfo).cast()
                    }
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
    for memory in mapped {
        unsafe { context.device.unmap_memory(memory) };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::vulkan::HostDescriptorWrite;

    fn write(sequence: u64, frame_index: u32) -> HostDescriptorWrite {
        HostDescriptorWrite {
            sequence,
            frame_index,
            resources: Vec::new(),
            samplers: Vec::new(),
            ranges: Vec::new(),
        }
    }

    #[test]
    fn frame_selection_separates_prior_and_current_writes() {
        let writes = [write(3, 2), write(1, 1), write(2, 2), write(4, 3)];
        let before = writes_before_frame(&writes, 2);
        assert_eq!(
            before
                .iter()
                .map(|write| (write.frame_index, write.sequence))
                .collect::<Vec<_>>(),
            [(1, 1)]
        );
        let current = frame_writes(&writes, 2);
        assert_eq!(
            current
                .iter()
                .map(|write| (write.frame_index, write.sequence))
                .collect::<Vec<_>>(),
            [(2, 2), (2, 3)]
        );
    }
}
