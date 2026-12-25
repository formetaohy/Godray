use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_image::PixelFormat;
use serde::{Serialize, Serializer};

use crate::history::QueryError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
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

    pub const fn from_read_write(read: bool, write: bool) -> Option<Self> {
        match (read, write) {
            (true, true) => Some(Self::ReadWrite),
            (true, false) => Some(Self::Read),
            (false, true) => Some(Self::Write),
            (false, false) => None,
        }
    }

    pub const fn merge(self, other: Self) -> Self {
        let read = matches!(self, Self::Read | Self::ReadWrite)
            || matches!(other, Self::Read | Self::ReadWrite);
        let write = matches!(self, Self::Write | Self::ReadWrite)
            || matches!(other, Self::Write | Self::ReadWrite);
        match (read, write) {
            (true, true) => Self::ReadWrite,
            (true, false) => Self::Read,
            (false, true) => Self::Write,
            (false, false) => Self::State,
        }
    }
}

impl Serialize for Access {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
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
    pub const fn is_action(self) -> bool {
        matches!(
            self,
            Self::Draw
                | Self::Dispatch
                | Self::DispatchMesh
                | Self::DispatchRays
                | Self::DispatchGraph
                | Self::Clear
                | Self::Copy
                | Self::CopyTexture
                | Self::CopyTiles
                | Self::Resolve
                | Self::ResolveRegion
                | Self::ResolveQuery
                | Self::WriteImmediate
                | Self::ExecuteIndirect
                | Self::AtomicCopy
                | Self::Discard
                | Self::BuildAccelerationStructure
                | Self::EmitPostbuild
                | Self::CopyAccelerationStructure
                | Self::Convert
                | Self::AccelerationStructureOperation
        )
    }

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

    pub const ALL: &'static [Self] = &[
        Self::Draw,
        Self::Dispatch,
        Self::DispatchMesh,
        Self::DispatchRays,
        Self::DispatchGraph,
        Self::Clear,
        Self::Copy,
        Self::CopyTexture,
        Self::CopyTiles,
        Self::Resolve,
        Self::ResolveRegion,
        Self::ResolveQuery,
        Self::WriteImmediate,
        Self::ExecuteIndirect,
        Self::StreamOutput,
        Self::RenderPass,
        Self::AtomicCopy,
        Self::Discard,
        Self::BuildAccelerationStructure,
        Self::EmitPostbuild,
        Self::CopyAccelerationStructure,
        Self::State,
        Self::Barrier,
        Self::Convert,
        Self::CopyDescriptors,
        Self::AccelerationStructureOperation,
        Self::Query,
        Self::Marker,
        Self::Present,
        Self::Execute,
        Self::Other,
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|kind| kind.name() == name)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct AccessRange {
    pub offset: u64,
    pub size: u64,
    pub access: Access,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct ElementAccess {
    pub stage: &'static str,
    pub set: u32,
    pub binding: u32,
    pub element: u32,
    pub access: BindingAccess,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ResourceDynamicAccess {
    #[serde(serialize_with = "crate::serde_support::object_id")]
    pub resource: ObjectId,
    pub access: Access,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<ElementAccess>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<AccessRange>,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub id: u32,
    pub kind: EventKind,
    pub label: String,
    pub contains_draw: bool,
    pub derived_pass: bool,
    pub accesses: Vec<ResourceAccess>,
    pub close_accesses: Vec<ResourceAccess>,
    pub dynamic: Vec<ResourceDynamicAccess>,
    pub draw: Option<DrawParameters>,
    pub pipeline: Option<ObjectId>,
    pub depth: Option<u32>,
    pub queue: Option<u32>,
    pub submission: Option<u64>,
}

impl Event {
    pub fn new(id: u32, kind: EventKind, label: String) -> Self {
        Self {
            id,
            kind,
            label,
            contains_draw: false,
            derived_pass: false,
            accesses: Vec::new(),
            close_accesses: Vec::new(),
            dynamic: Vec::new(),
            draw: None,
            pipeline: None,
            depth: None,
            queue: None,
            submission: None,
        }
    }

    pub fn is_draw_like(&self) -> bool {
        self.contains_draw || crate::view::is_draw(self.kind)
    }

    pub fn dynamic_access(&self, resource: ObjectId) -> Option<&ResourceDynamicAccess> {
        self.dynamic.iter().find(|entry| entry.resource == resource)
    }

    pub fn with_accesses(mut self, accesses: Vec<ResourceAccess>) -> Self {
        self.accesses = accesses;
        self
    }

    pub fn with_close_accesses(mut self, close_accesses: Vec<ResourceAccess>) -> Self {
        self.close_accesses = close_accesses;
        self
    }

    pub fn with_draw(mut self, draw: DrawParameters) -> Self {
        self.draw = Some(draw);
        self
    }

    pub fn with_pipeline(mut self, pipeline: Option<ObjectId>) -> Self {
        self.pipeline = pipeline;
        self
    }

    pub fn with_execution(mut self, depth: u32, queue: u32, submission: u64) -> Self {
        self.depth = Some(depth);
        self.queue = Some(queue);
        self.submission = Some(submission);
        self
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct PixelInfo {
    #[serde(skip)]
    pub format: PixelFormat,
    #[serde(rename = "format")]
    pub format_name: String,
    pub extent: [u32; 3],
    pub mip_levels: u32,
    pub layers: u32,
    pub samples: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct ResourceInfo {
    #[serde(serialize_with = "crate::serde_support::object_id")]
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
        self.events
            .binary_search_by_key(&event, |candidate| candidate.id)
            .ok()
            .map(|index| &self.events[index])
    }

    pub fn dynamic_candidates(&self, resource: ObjectId, writers_only: bool) -> Vec<u32> {
        self.events
            .iter()
            .filter(|event| crate::view::is_draw(event.kind))
            .filter(|event| {
                event.accesses.iter().any(|access| {
                    access.resource == resource && (!writers_only || access.access.is_write())
                })
            })
            .map(|event| event.id)
            .collect()
    }

    pub fn written_image(&self, event: u32) -> Option<ObjectId> {
        let event = self.event(event)?;
        event
            .accesses
            .iter()
            .filter(|access| access.access.is_write())
            .find_map(|access| {
                self.resources
                    .get(&access.resource)
                    .filter(|info| info.pixel.is_some())
                    .map(|info| info.id)
            })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct UsageRow {
    pub event: u32,
    pub kind: &'static str,
    pub access: Access,
    pub command: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<ElementAccess>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<AccessRange>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Usage {
    pub resource: ResourceInfo,
    pub rows: Vec<UsageRow>,
}

pub fn normalize_resource_kind(kind: &str) -> String {
    let lower = kind.to_lowercase().replace(' ', "-");
    if lower == "image" || lower.starts_with("texture") {
        "texture".to_owned()
    } else if lower == "image_view" || lower == "image-view" {
        "texture-view".to_owned()
    } else {
        lower
    }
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
            let dynamic = event.dynamic_access(resource);
            rows.push(UsageRow {
                event: event.id,
                kind: event.kind.name(),
                access: access.access,
                command: event.label.clone(),
                elements: dynamic
                    .map(|entry| entry.elements.clone())
                    .unwrap_or_default(),
                ranges: dynamic
                    .map(|entry| entry.ranges.clone())
                    .unwrap_or_default(),
            });
        }
    }
    Ok(Usage {
        resource: info,
        rows,
    })
}

#[derive(Clone, Debug, Serialize)]
pub struct PipelineInfo {
    #[serde(serialize_with = "crate::serde_support::object_id")]
    pub id: ObjectId,
    pub kind: String,
    #[serde(serialize_with = "crate::serde_support::map_pairs")]
    pub fields: Vec<(String, String)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SubmissionInfo {
    pub sequence: u64,
    pub kind: String,
    pub queue: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AttachmentReport {
    pub label: String,
    #[serde(serialize_with = "crate::serde_support::option_object_id")]
    pub resource: Option<ObjectId>,
}

#[derive(Clone, Debug, Serialize)]
pub struct VertexStream {
    pub binding: u32,
    #[serde(serialize_with = "crate::serde_support::object_id")]
    pub resource: ObjectId,
    pub offset: u64,
    pub size: Option<u64>,
    pub stride: u64,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct IndexStream {
    #[serde(serialize_with = "crate::serde_support::object_id")]
    pub resource: ObjectId,
    pub offset: u64,
    pub format: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct RasterizerStateReport {
    pub fill: String,
    pub cull: String,
    pub front_ccw: bool,
    pub depth_bias: f64,
    pub depth_bias_clamp: Option<f64>,
    pub slope_scaled_depth_bias: Option<f64>,
    pub depth_clip: Option<bool>,
    pub scissor: Option<bool>,
    pub multisample: Option<bool>,
    pub antialiased_line: Option<bool>,
    pub forced_samples: u32,
    pub conservative: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct BlendTargetReport {
    pub index: u32,
    pub enabled: bool,
    pub logic_op_enabled: bool,
    pub src_color: String,
    pub dst_color: String,
    pub color_op: String,
    pub src_alpha: String,
    pub dst_alpha: String,
    pub alpha_op: String,
    pub write_mask: u64,
    pub logic_op: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct BlendStateReport {
    pub alpha_to_coverage: bool,
    pub independent: Option<bool>,
    pub sample_mask: Option<u32>,
    pub targets: Vec<BlendTargetReport>,
}

#[derive(Clone, Debug, Serialize)]
pub struct StencilFaceReport {
    pub fail: String,
    pub pass: String,
    pub zfail: String,
    pub compare: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct DepthStencilStateReport {
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_compare: String,
    pub depth_bounds_test: Option<bool>,
    pub stencil_test: bool,
    pub stencil_read_mask: u8,
    pub stencil_write_mask: u8,
    pub front: StencilFaceReport,
    pub back: StencilFaceReport,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ViewportStateReport {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub min_depth: f64,
    pub max_depth: f64,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ScissorStateReport {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Debug, Serialize)]
pub struct RootParameterReport {
    pub index: u32,
    pub visibility: String,
    pub kind: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct BindingReport {
    pub stage: &'static str,
    pub kind: &'static str,
    pub set: u32,
    pub binding: u32,
    pub name: String,
    #[serde(serialize_with = "crate::serde_support::option_object_id")]
    pub resource: Option<ObjectId>,
    pub offset: u64,
    pub size: Option<u64>,
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<BindingAccess>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BindingAccess {
    Unused,
    Read,
    Write,
    ReadWrite,
    Unknown,
}

impl BindingAccess {
    pub const fn from_role(read: bool, write: bool) -> Self {
        match (read, write) {
            (true, true) => Self::ReadWrite,
            (true, false) => Self::Read,
            (false, true) => Self::Write,
            (false, false) => Self::Unused,
        }
    }

    pub const fn from_shader(access: godray_shader::access::BindingAccess) -> Self {
        Self::from_role(access.read, access.write)
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Unused => "unused",
            Self::Read => "read",
            Self::Write => "write",
            Self::ReadWrite => "read-write",
            Self::Unknown => "unknown",
        }
    }

    pub const fn reads(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    pub const fn writes(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }

    pub fn combine(self, other: Self) -> Self {
        if self == Self::Unknown || other == Self::Unknown {
            return Self::Unknown;
        }
        let read = self.reads() || other.reads();
        let write = self.writes() || other.writes();
        if !read && !write {
            return Self::Unused;
        }
        Self::from_role(read, write)
    }
}

impl Serialize for BindingAccess {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct DrawReport {
    pub frame: u32,
    pub event: u32,
    pub command: String,
    #[serde(serialize_with = "crate::serde_support::option_object_id")]
    pub pipeline: Option<ObjectId>,
    pub pipeline_kind: Option<String>,
    pub pipeline_detail: Option<String>,
    #[serde(serialize_with = "crate::serde_support::option_object_id")]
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
    pub rasterizer: Option<RasterizerStateReport>,
    pub blend: Option<BlendStateReport>,
    pub depth_stencil: Option<DepthStencilStateReport>,
    pub viewport_rects: Vec<ViewportStateReport>,
    pub scissor_rects: Vec<ScissorStateReport>,
    pub root_parameters: Vec<RootParameterReport>,
    pub bindings: Vec<BindingReport>,
    #[serde(skip)]
    pub internal_bindings: Vec<BindingReport>,
    pub extra: Vec<String>,
    #[serde(serialize_with = "serialize_object_ids")]
    pub resources: Vec<ObjectId>,
}

fn serialize_object_ids<S: Serializer>(
    value: &[ObjectId],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let values: Vec<u32> = value.iter().map(|id| id.raw()).collect();
    values.serialize(serializer)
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
