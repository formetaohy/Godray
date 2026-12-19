use lampas_core::ObjectId;
use lampas_image::{ClearValue, ImageAspect, TexelWindow};
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};
use thiserror::Error;

use crate::frame::Frame;
use crate::serde_support::HexBytes;

#[derive(Clone, Copy, Debug)]
pub struct HistoryRequest {
    pub image: ObjectId,
    pub x: u32,
    pub y: u32,
    pub mip_level: u32,
    pub array_layer: u32,
    pub aspect: ImageAspect,
}

#[derive(Clone, Debug, Serialize)]
pub struct HistoryWriter {
    pub event: u32,
    pub kind: &'static str,
    pub command: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<crate::ElementAccess>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<crate::AccessRange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryOutcome {
    Unprobed,
    Blocked,
    Wrote,
    SameValue,
    Untouched,
    DepthWritten,
    StencilWritten,
}

impl HistoryOutcome {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Unprobed => "unprobed",
            Self::Blocked => "blocked",
            Self::Wrote => "wrote",
            Self::SameValue => "sameValue",
            Self::Untouched => "untouched",
            Self::DepthWritten => "depthWritten",
            Self::StencilWritten => "stencilWritten",
        }
    }
}

impl Serialize for HistoryOutcome {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryResolution {
    Exact,
    Unknown,
}

impl Serialize for HistoryResolution {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(match self {
            Self::Exact => "exact",
            Self::Unknown => "unknown",
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct HistoryReading {
    bytes: [u8; 16],
    len: usize,
    value: [f64; 4],
    channels: u8,
}

impl HistoryReading {
    pub fn new(bytes: &[u8], value: [f64; 4], channels: u8) -> Self {
        let mut storage = [0u8; 16];
        let len = bytes.len().min(storage.len());
        storage[..len].copy_from_slice(&bytes[..len]);
        Self {
            bytes: storage,
            len,
            value,
            channels,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn value(&self) -> [f64; 4] {
        self.value
    }

    pub fn channels(&self) -> u8 {
        self.channels
    }
}

impl Serialize for HistoryReading {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("HistoryReading", 3)?;
        state.serialize_field("value", &self.value)?;
        state.serialize_field("channels", &self.channels)?;
        state.serialize_field("bytes", &HexBytes(self.bytes()))?;
        state.end()
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct HistorySnapshot {
    pub value: Option<HistoryReading>,
    pub samples: Vec<HistoryReading>,
    pub depth: Vec<HistoryReading>,
    pub stencil: Vec<HistoryReading>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct HistorySampleChange {
    pub samples: u32,
    pub written: u64,
    pub complete: bool,
}

impl HistorySampleChange {
    pub fn written_mask(self) -> Option<u64> {
        (self.samples > 0).then_some(self.written)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct HistoryVariantResult {
    pub name: &'static str,
    pub wrote: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct HistoryTests {
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_compare: u32,
    pub stencil_test: bool,
    pub cull_mode: u32,
    pub topology: u32,
    pub color_write_mask: Option<u32>,
    pub color_write_enable: Option<bool>,
    pub blend: bool,
    pub logic_op_enable: bool,
    pub logic_op: u32,
    pub channels: u8,
    pub rasterizer_discard: bool,
    pub sample_mask: [u32; 2],
    pub depth_read_only: bool,
    pub stencil_read_only: bool,
    pub discard_rectangles: Option<(u32, usize)>,
    pub exclusive_scissors: usize,
    pub viewport_known: bool,
    pub scissor_known: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct HistoryEntry {
    pub writer: HistoryWriter,
    pub carries_value: bool,
    pub outcome: HistoryOutcome,
    pub probed: bool,
    pub changed: bool,
    pub before: HistorySnapshot,
    pub after: HistorySnapshot,
    pub change: HistorySampleChange,
    pub blockers: Vec<&'static str>,
    pub blocked_by: Vec<&'static str>,
    #[serde(serialize_with = "crate::serde_support::option_clear_value")]
    pub clear: Option<ClearValue>,
    pub resolution: HistoryResolution,
    pub tests: Option<HistoryTests>,
    pub variants: Vec<HistoryVariantResult>,
}

#[derive(Clone, Debug, Serialize)]
pub struct History {
    #[serde(serialize_with = "crate::serde_support::object_id")]
    pub image: ObjectId,
    pub format: String,
    pub extent: [u32; 3],
    pub x: u32,
    pub y: u32,
    pub mip_level: u32,
    pub array_layer: u32,
    #[serde(serialize_with = "crate::serde_support::image_aspect")]
    pub aspect: ImageAspect,
    pub samples: u32,
    pub writers: Vec<HistoryWriter>,
    pub initial: Option<[f32; 4]>,
    pub end: Option<[f32; 4]>,
    pub entries: Vec<HistoryEntry>,
    pub initial_snapshot: Option<HistorySnapshot>,
    pub first_change: Option<usize>,
    pub truncated: bool,
    pub notes: Vec<String>,
    #[serde(serialize_with = "crate::serde_support::option_texel_window")]
    pub window: Option<TexelWindow>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum QueryError {
    #[error("resource {} is missing from the frame", .0.raw())]
    MissingResource(ObjectId),
    #[error("resource {} is a buffer and has no pixels", .0.raw())]
    NotImage(ObjectId),
    #[error(
        "resource {image} uses format {format}, which pixel history cannot read",
        image = .image.raw()
    )]
    UnreadableFormat { image: ObjectId, format: String },
    #[error("resource {} has no mip {} layer {}", .image.raw(), .mip, .layer)]
    MissingSubresource {
        image: ObjectId,
        mip: u32,
        layer: u32,
    },
    #[error("resource {} carries no {} aspect", .image.raw(), .aspect)]
    MissingAspect {
        image: ObjectId,
        aspect: &'static str,
    },
    #[error("pixel {},{} is outside {}x{} mip {}", .x, .y, .extent[0], .extent[1], .mip)]
    PixelOutside {
        image: ObjectId,
        extent: [u32; 3],
        mip: u32,
        x: u32,
        y: u32,
    },
}

pub fn history(
    frame: &Frame,
    request: HistoryRequest,
    initial: Option<[f32; 4]>,
    end: Option<[f32; 4]>,
) -> Result<History, QueryError> {
    let info = frame
        .resources
        .get(&request.image)
        .ok_or(QueryError::MissingResource(request.image))?;
    let pixel = match &info.pixel {
        Some(pixel) => pixel,
        None => {
            return Err(match &info.unreadable_format {
                Some(format) => QueryError::UnreadableFormat {
                    image: request.image,
                    format: format.clone(),
                },
                None => QueryError::NotImage(request.image),
            });
        }
    };
    if request.mip_level >= pixel.mip_levels || request.array_layer >= pixel.layers {
        return Err(QueryError::MissingSubresource {
            image: request.image,
            mip: request.mip_level,
            layer: request.array_layer,
        });
    }
    let extent = pixel.format.level_extent(pixel.extent, request.mip_level);
    if request.x >= extent[0] || request.y >= extent[1] {
        return Err(QueryError::PixelOutside {
            image: request.image,
            extent,
            mip: request.mip_level,
            x: request.x,
            y: request.y,
        });
    }
    let mut writers = Vec::new();
    for event in &frame.events {
        if event
            .accesses
            .iter()
            .any(|access| access.resource == request.image && access.access.is_write())
        {
            writers.push(HistoryWriter {
                event: event.id,
                kind: event.kind.name(),
                command: event.label.clone(),
                elements: Vec::new(),
                ranges: Vec::new(),
            });
        }
    }
    Ok(History {
        image: request.image,
        format: pixel.format_name.clone(),
        extent,
        x: request.x,
        y: request.y,
        mip_level: request.mip_level,
        array_layer: request.array_layer,
        aspect: request.aspect,
        samples: pixel.samples,
        writers,
        initial,
        end,
        entries: Vec::new(),
        initial_snapshot: None,
        first_change: None,
        truncated: false,
        notes: Vec::new(),
        window: None,
    })
}
