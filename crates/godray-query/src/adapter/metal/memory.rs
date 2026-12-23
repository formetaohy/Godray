use godray_core::ObjectId;
use godray_metal::file::Capture;
use godray_metal::layout;
use godray_model::metal as md;

use crate::memory::{MemoryAllocation, MemoryPlacement, MemoryReport, MemoryResource};

fn heap_type_name(value: u32) -> String {
    match value {
        0 => "automatic".to_owned(),
        1 => "placement".to_owned(),
        2 => "span".to_owned(),
        other => other.to_string(),
    }
}

struct ResourceMemory {
    kind: &'static str,
    bytes: Option<u64>,
    format: Option<String>,
    extent: Option<[u32; 3]>,
    backed: Option<(ObjectId, u64)>,
}

fn resource_memory(kind: &md::ResourceKind) -> Option<ResourceMemory> {
    Some(match kind {
        md::ResourceKind::Buffer(buffer) => ResourceMemory {
            kind: "buffer",
            bytes: Some(buffer.length),
            format: None,
            extent: None,
            backed: None,
        },
        md::ResourceKind::Texture(texture) => ResourceMemory {
            kind: "texture",
            bytes: texture_bytes(texture),
            format: layout::pixel_format(texture.pixel_format)
                .map(|format| format.bare_name().to_owned()),
            extent: Some(layout::expected_dimensions(texture)),
            backed: None,
        },
        md::ResourceKind::Tensor(tensor) => ResourceMemory {
            kind: "tensor",
            bytes: tensor.byte_len(),
            format: None,
            extent: None,
            backed: tensor.buffer.map(|buffer| (buffer.buffer, buffer.offset)),
        },
        md::ResourceKind::AccelerationStructure(acceleration) => ResourceMemory {
            kind: "acceleration-structure",
            bytes: (acceleration.size > 0).then_some(acceleration.size),
            format: None,
            extent: None,
            backed: None,
        },
        md::ResourceKind::IndirectCommandBuffer(_) => ResourceMemory {
            kind: "indirect-command-buffer",
            bytes: None,
            format: None,
            extent: None,
            backed: None,
        },
        md::ResourceKind::VisibleFunctionTable(_) => ResourceMemory {
            kind: "visible-function-table",
            bytes: None,
            format: None,
            extent: None,
            backed: None,
        },
        md::ResourceKind::IntersectionFunctionTable(_) => ResourceMemory {
            kind: "intersection-function-table",
            bytes: None,
            format: None,
            extent: None,
            backed: None,
        },
        md::ResourceKind::Heap(_) | md::ResourceKind::Fence | md::ResourceKind::Event(_) => {
            return None;
        }
    })
}

fn texture_bytes(texture: &md::TextureDesc) -> Option<u64> {
    layout::texture_layout(texture)
        .ok()
        .and_then(|slices| slices.last().map(|slice| slice.offset + slice.len))
}

pub fn memory_report(capture: &Capture, frame: u32) -> MemoryReport {
    let allocations = capture
        .resources
        .values()
        .filter_map(|resource| match &resource.resource.kind {
            md::ResourceKind::Heap(heap) => Some(
                MemoryAllocation::new(
                    resource.id,
                    "heap",
                    resource.resource.name.clone(),
                    heap.size,
                )
                .with_fields(vec![
                    ("heapType".to_owned(), heap_type_name(heap.heap_type)),
                    (
                        "options".to_owned(),
                        format!("{:#x}", heap.resource_options),
                    ),
                ]),
            ),
            _ => None,
        })
        .collect();
    let resources = capture
        .resources
        .values()
        .filter_map(|resource| {
            let memory = resource_memory(&resource.resource.kind)?;
            let placement = if let Some((backing, offset)) = memory.backed {
                MemoryPlacement::Backed {
                    resource: backing,
                    offset,
                }
            } else if let Some(placement) = capture.heap_placements.get(&resource.id) {
                MemoryPlacement::Allocated {
                    heap: placement.heap,
                    offset: placement.offset,
                }
            } else {
                MemoryPlacement::Committed
            };
            Some(
                MemoryResource::new(
                    resource.id,
                    memory.kind,
                    resource.resource.name.clone(),
                    placement,
                )
                .with_bytes(memory.bytes)
                .with_format(memory.format)
                .with_extent(memory.extent),
            )
        })
        .collect();
    MemoryReport::build(frame, resources, allocations)
}
