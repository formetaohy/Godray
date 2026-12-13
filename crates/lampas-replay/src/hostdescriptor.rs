use ash::vk;
use lampas_frame::Capture;

use crate::context::{DeviceAddressRange, HostAddressRangeMut, ResourceDescriptorInfo};
use crate::error::Error;
use crate::federation::Federation;
use crate::object::Scene;

const RESOURCE_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_002;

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
        for resource in &write.resources {
            device_ranges.push(DeviceAddressRange {
                address: scene.buffer_address(resource.buffer)? + resource.offset,
                size: resource.size,
            });
        }
        let infos: Vec<ResourceDescriptorInfo> = write
            .resources
            .iter()
            .enumerate()
            .map(|(index, resource)| ResourceDescriptorInfo {
                s_type: RESOURCE_DESCRIPTOR_INFO_EXT,
                p_next: std::ptr::null(),
                descriptor_type: resource.descriptor_type as i32,
                data: &device_ranges[index],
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
