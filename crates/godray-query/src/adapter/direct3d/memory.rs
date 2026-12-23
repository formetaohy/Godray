use godray_direct3d::file::Capture;
use godray_model::direct3d as md;

use crate::memory::{MemoryAllocation, MemoryPlacement, MemoryReport, MemoryResource};

fn heap_type_name(value: u32) -> String {
    match value {
        1 => "default".to_owned(),
        2 => "upload".to_owned(),
        3 => "readback".to_owned(),
        4 => "custom".to_owned(),
        other => other.to_string(),
    }
}

fn placement(value: md::ResourcePlacement) -> MemoryPlacement {
    match value {
        md::ResourcePlacement::Committed => MemoryPlacement::Committed,
        md::ResourcePlacement::Placed { heap, offset } => MemoryPlacement::Allocated {
            heap,
            offset: Some(offset),
        },
        md::ResourcePlacement::Reserved => MemoryPlacement::Reserved,
    }
}

pub fn memory_report(capture: &Capture, frame: u32) -> MemoryReport {
    let allocations = capture
        .heaps
        .iter()
        .map(|(&id, heap)| {
            MemoryAllocation::new(
                id,
                "heap",
                capture.names.get(&id).cloned().unwrap_or_default(),
                heap.size,
            )
            .with_fields(vec![
                ("heapType".to_owned(), heap_type_name(heap.heap_type)),
                ("flags".to_owned(), format!("{:#x}", heap.flags)),
            ])
        })
        .collect();
    let resources = capture
        .resources
        .values()
        .map(|resource| {
            let desc = &resource.resource;
            let (kind, bytes, format, extent) = match &desc.kind {
                md::ResourceKind::Buffer { size } => ("buffer", Some(*size), None, None),
                md::ResourceKind::Texture(texture) => {
                    let extent = match texture.dimension {
                        md::TextureDimension::Texture3D => [
                            u32::try_from(texture.width).unwrap_or(0),
                            texture.height,
                            u32::from(texture.depth_or_array_size),
                        ],
                        md::TextureDimension::Texture1D | md::TextureDimension::Texture2D => {
                            [u32::try_from(texture.width).unwrap_or(0), texture.height, 1]
                        }
                    };
                    (
                        "texture",
                        godray_direct3d::subresource::content_size(desc).ok(),
                        desc.pixel_format()
                            .map(|format| format.bare_name().to_owned()),
                        Some(extent),
                    )
                }
            };
            MemoryResource::new(
                resource.id,
                kind,
                resource.name.clone(),
                placement(desc.placement),
            )
            .with_bytes(bytes)
            .with_format(format)
            .with_extent(extent)
        })
        .collect();
    MemoryReport::build(frame, resources, allocations)
}
