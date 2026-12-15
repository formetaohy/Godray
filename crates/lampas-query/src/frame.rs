use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_image::{ImageAspect, PixelFormat};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    State,
    ReadWrite,
}

impl Access {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::State => "state",
            Self::ReadWrite => "read-write",
        }
    }

    pub const fn is_write(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Draw,
    Dispatch,
    DispatchMesh,
    DispatchRays,
    DispatchGraph,
    Clear,
    Copy,
    CopyTexture,
    CopyTiles,
    Resolve,
    ResolveRegion,
    ResolveQuery,
    WriteImmediate,
    ExecuteIndirect,
    StreamOutput,
    RenderPass,
    AtomicCopy,
    Discard,
    BuildAccelerationStructure,
    EmitPostbuild,
    CopyAccelerationStructure,
    State,
    Barrier,
    Convert,
    CopyDescriptors,
    AccelerationStructureOperation,
    Query,
    Marker,
    Present,
    Execute,
    Other,
}

impl EventKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Draw => "draw",
            Self::Dispatch => "dispatch",
            Self::DispatchMesh => "dispatch-mesh",
            Self::DispatchRays => "dispatch-rays",
            Self::DispatchGraph => "dispatch-graph",
            Self::Clear => "clear",
            Self::Copy => "copy",
            Self::CopyTexture => "copy-texture",
            Self::CopyTiles => "copy-tiles",
            Self::Resolve => "resolve",
            Self::ResolveRegion => "resolve-region",
            Self::ResolveQuery => "resolve-query",
            Self::WriteImmediate => "write-immediate",
            Self::ExecuteIndirect => "execute-indirect",
            Self::StreamOutput => "stream-output",
            Self::RenderPass => "render-pass",
            Self::AtomicCopy => "atomic-copy",
            Self::Discard => "discard",
            Self::BuildAccelerationStructure => "build-as",
            Self::EmitPostbuild => "emit-postbuild",
            Self::CopyAccelerationStructure => "copy-as",
            Self::State => "state",
            Self::Barrier => "barrier",
            Self::Convert => "convert",
            Self::CopyDescriptors => "copy-descriptors",
            Self::AccelerationStructureOperation => "rtas",
            Self::Query => "query",
            Self::Marker => "marker",
            Self::Present => "present",
            Self::Execute => "execute",
            Self::Other => "event",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceAccess {
    pub resource: ObjectId,
    pub access: Access,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawParameters {
    pub sub: u32,
    pub vertex_count: u32,
    pub index_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
}

impl DrawParameters {
    pub fn direct(
        vertex_count: u32,
        index_count: u32,
        instance_count: u32,
        first_vertex: u32,
        first_index: u32,
        vertex_offset: i32,
        first_instance: u32,
    ) -> Self {
        Self {
            sub: 0,
            vertex_count,
            index_count,
            instance_count,
            first_vertex,
            first_index,
            vertex_offset,
            first_instance,
        }
    }

    pub fn elements(&self) -> u32 {
        if self.index_count > 0 {
            self.index_count
        } else {
            self.vertex_count
        }
    }

    pub fn instance_range(&self) -> std::ops::Range<u32> {
        self.first_instance..self.first_instance.saturating_add(self.instance_count)
    }
}

#[derive(Clone, Debug)]
pub struct Event {
    pub id: u32,
    pub kind: EventKind,
    pub label: String,
    pub accesses: Vec<ResourceAccess>,
    pub draw: Option<DrawParameters>,
}

impl Event {
    pub fn new(id: u32, kind: EventKind, label: String) -> Self {
        Self {
            id,
            kind,
            label,
            accesses: Vec::new(),
            draw: None,
        }
    }

    pub fn with_accesses(mut self, accesses: Vec<ResourceAccess>) -> Self {
        self.accesses = accesses;
        self
    }

    pub fn with_draw(mut self, draw: DrawParameters) -> Self {
        self.draw = Some(draw);
        self
    }
}

#[derive(Clone, Debug)]
pub struct PixelInfo {
    pub format: PixelFormat,
    pub format_name: String,
    pub extent: [u32; 3],
    pub mip_levels: u32,
    pub layers: u32,
    pub samples: u32,
}

#[derive(Clone, Debug)]
pub struct ResourceInfo {
    pub id: ObjectId,
    pub kind: String,
    pub name: String,
    pub pixel: Option<PixelInfo>,
    pub unreadable_format: Option<String>,
}

impl ResourceInfo {
    pub fn buffer(id: ObjectId, name: String) -> Self {
        Self {
            id,
            kind: "buffer".to_owned(),
            name,
            pixel: None,
            unreadable_format: None,
        }
    }

    pub fn texture(id: ObjectId, kind: &str, name: String, pixel: PixelInfo) -> Self {
        Self {
            id,
            kind: kind.to_owned(),
            name,
            pixel: Some(pixel),
            unreadable_format: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub frame: u32,
    pub events: Vec<Event>,
    pub resources: BTreeMap<ObjectId, ResourceInfo>,
    pub presented: Option<ObjectId>,
}

impl Frame {
    pub fn event(&self, event: u32) -> Option<&Event> {
        self.events.iter().find(|candidate| candidate.id == event)
    }
}

#[derive(Clone, Debug)]
pub struct UsageRow {
    pub event: u32,
    pub access: Access,
    pub command: String,
}

#[derive(Clone, Debug)]
pub struct Usage {
    pub resource: ResourceInfo,
    pub rows: Vec<UsageRow>,
}

pub fn usage(frame: &Frame, resource: ObjectId) -> Result<Usage, QueryError> {
    let info = frame
        .resources
        .get(&resource)
        .cloned()
        .ok_or(QueryError::MissingResource(resource))?;
    let mut rows = Vec::new();
    for event in &frame.events {
        for access in &event.accesses {
            if access.resource != resource {
                continue;
            }
            rows.push(UsageRow {
                event: event.id,
                access: access.access,
                command: event.label.clone(),
            });
        }
    }
    Ok(Usage {
        resource: info,
        rows,
    })
}

#[derive(Clone, Copy, Debug)]
pub struct HistoryRequest {
    pub image: ObjectId,
    pub x: u32,
    pub y: u32,
    pub mip_level: u32,
    pub array_layer: u32,
    pub aspect: ImageAspect,
}

#[derive(Clone, Debug)]
pub struct HistoryWriter {
    pub event: u32,
    pub kind: &'static str,
    pub command: String,
}

#[derive(Clone, Debug)]
pub struct History {
    pub image: ObjectId,
    pub format: String,
    pub extent: [u32; 3],
    pub x: u32,
    pub y: u32,
    pub mip_level: u32,
    pub array_layer: u32,
    pub aspect: ImageAspect,
    pub samples: u32,
    pub writers: Vec<HistoryWriter>,
    pub initial: Option<[f32; 4]>,
    pub end: Option<[f32; 4]>,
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
    })
}

#[derive(Clone, Debug)]
pub struct PipelineInfo {
    pub id: ObjectId,
    pub kind: String,
    pub fields: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct SubmissionInfo {
    pub sequence: u64,
    pub kind: String,
    pub queue: String,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct TimestampSample {
    pub event: u32,
    pub heap: ObjectId,
    pub query: u32,
    pub ticks: u64,
    pub nanoseconds: f64,
}

#[derive(Clone, Debug)]
pub struct QueryValues {
    pub heap: ObjectId,
    pub query_type: u32,
    pub counters: u32,
    pub values: Vec<u64>,
}

#[derive(Clone, Debug)]
pub struct TimingInfo {
    pub timestamp_frequency: u64,
    pub samples: Vec<TimestampSample>,
    pub queries: Vec<QueryValues>,
}

#[derive(Clone, Debug)]
pub struct AttachmentReport {
    pub label: String,
    pub resource: Option<ObjectId>,
}

#[derive(Clone, Debug)]
pub struct VertexStream {
    pub binding: u32,
    pub resource: ObjectId,
    pub offset: u64,
    pub size: Option<u64>,
    pub stride: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct IndexStream {
    pub resource: ObjectId,
    pub offset: u64,
    pub format: u32,
}

#[derive(Clone, Debug, Default)]
pub struct DrawReport {
    pub frame: u32,
    pub event: u32,
    pub command: String,
    pub pipeline: Option<ObjectId>,
    pub pipeline_kind: Option<String>,
    pub pipeline_detail: Option<String>,
    pub state_object: Option<ObjectId>,
    pub facts: Vec<String>,
    pub render_targets: Vec<AttachmentReport>,
    pub depth: Option<AttachmentReport>,
    pub topology: Option<u32>,
    pub vertex_buffers: Vec<VertexStream>,
    pub index_buffer: Option<IndexStream>,
    pub viewports: usize,
    pub scissors: usize,
    pub stencil_ref: u32,
    pub blend_factor: Option<[f32; 4]>,
    pub extra: Vec<String>,
    pub resources: Vec<ObjectId>,
}

impl DrawReport {
    pub fn new(frame: u32, event: u32, command: String) -> Self {
        Self {
            frame,
            event,
            command,
            ..Self::default()
        }
    }
}
