use godray_direct3d::opengl::Capture;
use godray_model::opengl as md;

use crate::memory::{MemoryPlacement, MemoryReport, MemoryResource};

pub fn memory_report(capture: &Capture, frame: u32) -> MemoryReport {
    let resources = capture
        .resources
        .values()
        .filter_map(|resource| {
            let desc = &resource.resource;
            let kind = desc.kind_name();
            let is_memory = matches!(
                desc.kind,
                md::ResourceKind::Buffer(_)
                    | md::ResourceKind::Texture(_)
                    | md::ResourceKind::Renderbuffer(_)
            );
            if !is_memory {
                return None;
            }
            let name = capture.names.get(&resource.id).cloned().unwrap_or_default();
            let (bytes, format, extent) = match &desc.kind {
                md::ResourceKind::Buffer(buffer) => (Some(buffer.size), None, None),
                md::ResourceKind::Texture(texture) => (
                    godray_direct3d::opengl::canonical_size(desc).ok(),
                    texture
                        .pixel_format
                        .map(|format| format.bare_name().to_owned()),
                    Some(texture.base_extent()),
                ),
                md::ResourceKind::Renderbuffer(renderbuffer) => (
                    None,
                    renderbuffer
                        .pixel_format
                        .map(|format| format.bare_name().to_owned()),
                    Some([renderbuffer.width.max(1), renderbuffer.height.max(1), 1]),
                ),
                _ => (None, None, None),
            };
            Some(
                MemoryResource::new(resource.id, kind, name, MemoryPlacement::Committed)
                    .with_bytes(bytes)
                    .with_format(format)
                    .with_extent(extent),
            )
        })
        .collect();
    MemoryReport::build(frame, resources, Vec::new())
}
