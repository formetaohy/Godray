use godray_format::ChunkId;
use thiserror::Error;

use crate::vulkan::ContentStage;

#[derive(Debug, Error)]
pub enum Error {
    #[error("encode: {0}")]
    Binary(#[from] godray_core::binary::Error),
    #[error("unknown record chunk {0}")]
    UnknownChunk(ChunkId),
    #[error("unknown {kind} discriminant {value}")]
    UnknownTag { kind: &'static str, value: u32 },
    #[error("unknown pixel format code {code}")]
    UnknownPixelFormat { code: u32 },
    #[error("{kind} {value} exceeds the {limit} limit the capture format allows")]
    OutOfRange {
        kind: &'static str,
        value: u64,
        limit: u64,
    },
    #[error("{kind} is zero and cannot describe a resource")]
    MissingDimension { kind: &'static str },
    #[error(
        "aspect specific layout {layout:#x} cannot apply to a depth/stencil image whose aspects transition together"
    )]
    AspectSpecificLayout { layout: u32 },
    #[error("content payload ends while reading {part}")]
    TruncatedContent { part: &'static str },
    #[error(
        "content alias from {stage:?} to {source_stage:?} is not a forward reference the capture format allows"
    )]
    InvalidContentAlias {
        stage: ContentStage,
        source_stage: ContentStage,
    },
    #[error(
        "content sparse patch from {stage:?} to {source_stage:?} is not a forward reference the capture format allows"
    )]
    InvalidContentSparse {
        stage: ContentStage,
        source_stage: ContentStage,
    },
}

pub type Result<T> = std::result::Result<T, Error>;
