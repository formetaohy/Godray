use godray_direct3d::d3d11::{Capture, canonical_size};
use godray_image::PixelFormat;
use godray_model::direct3d11 as md;

use crate::memory::{MemoryPlacement, MemoryReport, MemoryResource};

fn texture_format(format: u32, bind_flags: u32) -> Option<String> {
    PixelFormat::from_dxgi_resource_code(format, bind_flags & 0x40 != 0)
        .map(|format| format.bare_name().to_owned())
}

pub fn memory_report(capture: &Capture, frame: u32) -> MemoryReport {
    let resources = capture
        .resources
        .values()
        .map(|resource| {
            let desc = &resource.resource;
            let name = capture.names.get(&resource.id).cloned().unwrap_or_default();
            let (kind, bytes, format, extent) = match &desc.kind {
                md::ResourceKind::Buffer(buffer) => {
                    ("buffer", Some(u64::from(buffer.byte_width)), None, None)
                }
                md::ResourceKind::Texture1D(texture) => (
                    "texture",
                    canonical_size(desc).ok(),
                    texture_format(texture.format, texture.bind_flags),
                    Some([texture.width, 1, 1]),
                ),
                md::ResourceKind::Texture2D(texture) => (
                    "texture",
                    canonical_size(desc).ok(),
                    texture_format(texture.format, texture.bind_flags),
                    Some([texture.width, texture.height, 1]),
                ),
                md::ResourceKind::Texture3D(texture) => (
                    "texture",
                    canonical_size(desc).ok(),
                    texture_format(texture.format, texture.bind_flags),
                    Some([texture.width, texture.height, texture.depth]),
                ),
            };
            MemoryResource::new(resource.id, kind, name, MemoryPlacement::Committed)
                .with_bytes(bytes)
                .with_format(format)
                .with_extent(extent)
        })
        .collect();
    MemoryReport::build(frame, resources, Vec::new())
}
