use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    GeometryQuery(#[from] crate::geometry::Error),
    #[error("{0}")]
    AccelerationQuery(#[from] crate::acceleration::Error),
    #[error(
        "top-level instance references acceleration structure address 0x{reference:x}, which resolves to no captured structure"
    )]
    AccelerationInstanceReference { reference: u64 },
    #[error(
        "acceleration structure {id}@{offset} referenced by an instance was not built in this frame or has the wrong kind"
    )]
    AccelerationReferencedStructure { id: u32, offset: u64 },
    #[error(
        "acceleration structure {id}@{offset} nests deeper than two mid-level acceleration structure levels"
    )]
    AccelerationInstanceDepth { id: u32, offset: u64 },
    #[error("{0}")]
    VulkanGeometry(#[from] godray_frame::geometry::Error),
    #[error("{0}")]
    MeshGeometry(#[from] godray_frame::meshgeom::Error),
    #[error("{0}")]
    Frame(#[from] godray_frame::Error),
    #[error("{0}")]
    Replay(#[from] godray_replay::Error),
    #[error("{0}")]
    UnsupportedQuery(String),
    #[error("{0}")]
    Direct3D(#[from] godray_direct3d::file::Error),
    #[error("{0}")]
    Metal(#[from] godray_metal::file::Error),
    #[error("json encoding failure: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Image(#[from] godray_image::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("exists: {path}")]
    DestinationExists { path: PathBuf },
    #[error("{0} has no presented image")]
    NoPresentedImage(PathBuf),
    #[error("{path} has no event {event}")]
    MissingEvent { path: PathBuf, event: u32 },
    #[error("{path} has no resource {resource}")]
    MissingResource { path: PathBuf, resource: u32 },
    #[error("resource {id} has no mip {mip} layer {layer}")]
    MissingSubresource { id: u32, mip: u32, layer: u32 },
    #[error("resource {id} mip {mip} layer {layer} has no {aspect} aspect")]
    MissingSubresourceAspect {
        id: u32,
        mip: u32,
        layer: u32,
        aspect: &'static str,
    },
    #[error("resource {id} has no {aspect} aspect")]
    MissingAspect { id: u32, aspect: &'static str },
    #[error("resource {0} content is incomplete")]
    IncompleteContent(u32),
    #[error("replay raised {count} Direct3D 12 validation error(s):\n{messages}")]
    Direct3DValidation { count: usize, messages: String },
    #[error("replay raised {count} Direct3D 11 validation error(s):\n{messages}")]
    Direct3D11Validation { count: usize, messages: String },
    #[error("replay raised {count} Metal validation error(s):\n{messages}")]
    MetalValidation { count: usize, messages: String },
}
