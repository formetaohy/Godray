use ash::vk;
use lampas_frame::Capture;

use crate::context::{
    DeviceAddressRange, HostAddressRangeMut, ResourceDescriptorInfo, TexelBufferDescriptorInfo,
};
use crate::error::Error;
use crate::federation::Federation;
use crate::object::Scene;

const RESOURCE_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_002;
const TEXEL_BUFFER_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_000;

pub fn apply(federation: &Federation, capture: &Capture, scene: &Scene) -> Result<(), Error> {
    let mut writes = capture.host_descriptor_writes.clone();
    writes.sort_by_key(|write| write.sequence);
    for write in writes {
        apply_one(federation, capture, scene, &write)?;
    }
    Ok(())
}

fn apply_one(
    federation: &Federation,
    capture: &Capture,
    scene: &Scene,
    write: &lampas_model::vulkan::HostDescriptorWrite,
) -> Result<(), Error> {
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
        enum ResourceRef {
            Range(usize),
            Texel(usize),
        }
        let mut references = Vec::with_capacity(write.resources.len());
        for resource in &write.resources {
            let range = DeviceAddressRange {
                address: scene.buffer_address(resource.buffer)? + resource.offset,
                size: resource.size,
            };
            let kind = vk::DescriptorType::from_raw(resource.descriptor_type as i32);
            if matches!(
                kind,
                vk::DescriptorType::UNIFORM_TEXEL_BUFFER | vk::DescriptorType::STORAGE_TEXEL_BUFFER
            ) {
                references.push(ResourceRef::Texel(texel_infos.len()));
                texel_infos.push(TexelBufferDescriptorInfo {
                    s_type: TEXEL_BUFFER_DESCRIPTOR_INFO_EXT,
                    p_next: std::ptr::null(),
                    format: resource.format as i32,
                    address_range: range,
                });
            } else {
                references.push(ResourceRef::Range(device_ranges.len()));
                device_ranges.push(range);
            }
        }
        let infos: Vec<ResourceDescriptorInfo> = write
            .resources
            .iter()
            .zip(references)
            .map(|(resource, reference)| ResourceDescriptorInfo {
                s_type: RESOURCE_DESCRIPTOR_INFO_EXT,
                p_next: std::ptr::null(),
                descriptor_type: resource.descriptor_type as i32,
                data: match reference {
                    ResourceRef::Range(index) => &device_ranges[index],
                    ResourceRef::Texel(index) => {
                        (&texel_infos[index] as *const TexelBufferDescriptorInfo).cast()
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
