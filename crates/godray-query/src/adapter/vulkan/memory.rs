use godray_image::{ImageAspect, PixelFormat};
use godray_model::vulkan::{Image, MemoryBinding, Object, names};
use godray_vulkan::frame::Capture;

use crate::memory::{MemoryAllocation, MemoryPlacement, MemoryReport, MemoryResource};

fn bind_placement(binding: &MemoryBinding) -> MemoryPlacement {
    match binding.memory {
        Some(heap) => MemoryPlacement::Allocated {
            heap,
            offset: Some(binding.offset),
        },
        None => MemoryPlacement::Unbound,
    }
}

fn mip_dimension(value: u32, mip: u32) -> u32 {
    value.checked_shr(mip).unwrap_or(0).max(1)
}

fn planar_bytes(format: PixelFormat, image: &Image) -> Option<u64> {
    let planes = format.plane_count()?;
    let extent = [
        image.extent[0].max(1),
        image.extent[1].max(1),
        image.extent[2].max(1),
    ];
    let mips = image.mip_levels.max(1);
    let layers = image.array_layers.max(1);
    let mut total = 0u64;
    for plane in 0..planes {
        let aspect = match plane {
            0 => ImageAspect::Plane0,
            1 => ImageAspect::Plane1,
            2 => ImageAspect::Plane2,
            _ => return None,
        };
        let layout = format.aspect_layout(aspect)?;
        total = total.checked_add(layout.size_of_extent(extent, mips, layers))?;
    }
    total.checked_mul(u64::from(image.samples.max(1)))
}

fn block_bytes(format: PixelFormat, image: &Image) -> Option<u64> {
    let block = format.block();
    let extent = [
        image.extent[0].max(1),
        image.extent[1].max(1),
        image.extent[2].max(1),
    ];
    let mips = image.mip_levels.max(1);
    let layers = image.array_layers.max(1);
    let mut total = 0u64;
    for _ in 0..layers {
        for mip in 0..mips {
            let width = mip_dimension(extent[0], mip);
            let height = mip_dimension(extent[1], mip);
            let depth = mip_dimension(extent[2], mip);
            let blocks_x = u64::from(width.div_ceil(block.width.max(1)));
            let blocks_y = u64::from(height.div_ceil(block.height.max(1)));
            let blocks_z = u64::from(depth.div_ceil(block.depth.max(1)));
            let bytes = blocks_x
                .checked_mul(blocks_y)?
                .checked_mul(blocks_z)?
                .checked_mul(u64::from(block.bytes))?;
            total = total.checked_add(bytes)?;
        }
    }
    total.checked_mul(u64::from(image.samples.max(1)))
}

fn image_footprint(image: &Image, format: PixelFormat) -> Option<u64> {
    if image.memory.size > 0 {
        return Some(image.memory.size);
    }
    if format.plane_count().is_some() {
        planar_bytes(format, image)
    } else {
        block_bytes(format, image)
    }
}

pub fn memory_report(capture: &Capture, frame: u32) -> MemoryReport {
    let mut resources = Vec::new();
    let mut allocations = Vec::new();
    for entry in capture.objects.iter() {
        let id = entry.id;
        let name = entry.name.clone();
        match &entry.object {
            Object::Memory(memory) => {
                let mut fields = vec![(
                    "memoryType".to_owned(),
                    memory.memory_type_index.to_string(),
                )];
                if let Some(physical) = capture
                    .devices
                    .get(entry.device.unwrap_or(0) as usize)
                    .and_then(|device| {
                        capture
                            .physical_devices
                            .get(device.physical_device as usize)
                    })
                    && let Some(memory_type) =
                        physical.memory_types.get(memory.memory_type_index as usize)
                {
                    fields.push((
                        "properties".to_owned(),
                        names::memory_property(memory_type.flags),
                    ));
                    fields.push(("heap".to_owned(), memory_type.heap.to_string()));
                }
                allocations.push(
                    MemoryAllocation::new(id, "memory", name, memory.allocation_size)
                        .with_fields(fields),
                );
            }
            Object::Buffer(buffer) => {
                let bytes = if buffer.memory.size > 0 {
                    buffer.memory.size
                } else {
                    buffer.size
                };
                resources.push(
                    MemoryResource::new(id, "buffer", name, bind_placement(&buffer.memory))
                        .with_bytes(Some(bytes)),
                );
            }
            Object::Image(image) => {
                let format = PixelFormat::from_vulkan_raw(image.effective_format());
                let bytes = format.and_then(|format| image_footprint(image, format));
                resources.push(
                    MemoryResource::new(id, "texture", name, bind_placement(&image.memory))
                        .with_bytes(bytes)
                        .with_format(format.map(|format| format.bare_name().to_owned()))
                        .with_extent(Some(image.extent)),
                );
            }
            Object::Tensor(tensor) => {
                resources.push(
                    MemoryResource::new(id, "tensor", name, bind_placement(&tensor.memory))
                        .with_bytes((tensor.memory.size > 0).then_some(tensor.memory.size)),
                );
            }
            Object::AccelerationStructure(structure) => {
                let placement = if let Some(backing) = structure.backing {
                    MemoryPlacement::Backed {
                        resource: backing,
                        offset: structure.backing_offset,
                    }
                } else if let Some(heap) = structure.nv.as_ref().and_then(|nv| nv.memory.memory) {
                    MemoryPlacement::Allocated {
                        heap,
                        offset: Some(
                            structure
                                .nv
                                .as_ref()
                                .map(|nv| nv.memory.offset)
                                .unwrap_or(0),
                        ),
                    }
                } else {
                    MemoryPlacement::Unbound
                };
                resources.push(
                    MemoryResource::new(id, "acceleration-structure", name, placement)
                        .with_bytes((structure.size > 0).then_some(structure.size)),
                );
            }
            Object::Micromap(micromap) => {
                let placement = match micromap.backing {
                    Some(backing) => MemoryPlacement::Backed {
                        resource: backing,
                        offset: micromap.backing_offset,
                    },
                    None => MemoryPlacement::Unbound,
                };
                resources.push(
                    MemoryResource::new(id, "micromap", name, placement)
                        .with_bytes((micromap.size > 0).then_some(micromap.size)),
                );
            }
            _ => {}
        }
    }
    MemoryReport::build(frame, resources, allocations)
}
