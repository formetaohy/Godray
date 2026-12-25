use std::collections::BTreeMap;

use serde::Serialize;

use crate::{DrawParameters, Event, EventKind, Frame, ResourceInfo, TimingInfo};

pub mod acceleration;
pub mod calls;
pub mod database;
pub mod geometry;
pub mod image;
pub mod profile;
pub mod replay;
pub mod shader;
pub mod stack;
pub mod trace;

pub use acceleration::{
    AccelerationExportView, AccelerationGeometryView, AccelerationIndexView,
    AccelerationInstanceView, AccelerationKeyView, AccelerationMotionView, AccelerationOmmView,
    AccelerationSliceView, AccelerationStrideView, AccelerationStructureView, AccelerationView,
};
pub use calls::{CallView, CallsView, text as calls_text};
pub use database::{
    DatabaseApplicationView, DatabaseCaptureView, DatabaseGroupView, DatabaseOperationView,
    DatabasePipelineView, DatabaseStateObjectView, DatabaseView, DatabasesView,
};
pub use geometry::{
    GeometryColumnView, GeometryDrawListView, GeometryDrawParametersView, GeometryDrawView,
    GeometryExportView, GeometryRowView, GeometryStageColumnView, GeometryStageView, GeometryView,
    MeshGeometryView, MeshPrimitiveView, MeshVertexView, MeshletView, TessellationGeometryView,
};
pub use image::{ImageChannelDifferenceView, ImageDifferenceView};
pub use profile::{GpuProfileView, ProfilePhaseView, ProfileSpanView, ProfileView};
pub use replay::{
    ReplayCapabilityView, ReplayCompareState, ReplayCompareView, ReplayCoverageView,
    ReplayDifferenceView, ReplayFirstDifferenceView, ReplayImageDifferenceView, ReplayImageView,
    ReplayQueryView, ReplayView,
};
pub use shader::{
    BindingReflectionView, EntryReflectionView, HeapBindingReflectionView, LayoutEntryView,
    PushConstantReflectionView, ReflectionView, ShaderBindingView, ShaderEntryPointView,
    ShaderFunctionView, ShaderHeapBindingView, ShaderLineView, ShaderMatchView,
    ShaderReflectionView, ShaderSearchView, ShaderView, ShadersView, debug_columns,
    debug_line_rows,
};
pub use stack::{StackFrameView, StackView};
pub use trace::{
    BarrierSignatureView, InvocationView, MessageArgumentView, MessageInvocationView,
    MessageRecordView, MessageSiteView, MessagesView, ScalarValueView, ShaderTraceRecordView,
    ShaderTraceView, SourceLocationView, TracePointView, TraceSimulationPhaseView,
    TraceSimulationSubgroupView, TraceSimulationView, validation_view,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DrawView {
    pub vertex_count: u32,
    pub index_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
}

impl DrawView {
    pub fn new(draw: &DrawParameters) -> Self {
        Self {
            vertex_count: draw.vertex_count,
            index_count: draw.index_count,
            instance_count: draw.instance_count,
            first_vertex: draw.first_vertex,
            first_index: draw.first_index,
            vertex_offset: draw.vertex_offset,
            first_instance: draw.first_instance,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AccessView {
    pub resource: u32,
    pub access: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EventView {
    pub id: u32,
    pub kind: &'static str,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pass: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submission: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draw: Option<DrawView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub accesses: Vec<AccessView>,
}

impl EventView {
    pub fn new(event: &Event) -> Self {
        Self {
            id: event.id,
            kind: event.kind.name(),
            label: event.label.clone(),
            pipeline: event.pipeline.map(|id| id.raw()),
            depth: event.depth,
            pass: event.derived_pass.then_some("derived"),
            queue: event.queue,
            submission: event.submission,
            draw: event.draw.as_ref().map(DrawView::new),
            accesses: event
                .accesses
                .iter()
                .map(|access| AccessView {
                    resource: access.resource.raw(),
                    access: access.access.name(),
                })
                .collect(),
        }
    }

    pub fn row(&self, queue: &str, depend: Option<&str>) -> String {
        let depth = self
            .depth
            .map_or_else(|| "-".to_owned(), |depth| depth.to_string());
        let mut row = format!(
            "event {} kind={} depth={depth} queue={queue}",
            self.id, self.kind
        );
        if let Some(pipeline) = self.pipeline {
            row.push_str(&format!(" pipeline={pipeline}"));
        }
        if let Some(depend) = depend {
            row.push_str(&format!(" dep={depend}"));
        }
        if let Some(pass) = self.pass {
            row.push_str(&format!(" pass={pass}"));
        }
        row.push_str(&format!(
            " label={}",
            crate::adapter::format::quote(&self.label)
        ));
        row
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EventsView {
    pub frame: u32,
    pub total: usize,
    pub events: Vec<EventView>,
}

pub fn is_draw(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Draw
            | EventKind::Dispatch
            | EventKind::DispatchMesh
            | EventKind::DispatchRays
            | EventKind::DispatchGraph
            | EventKind::ExecuteIndirect
    )
}

pub fn is_dispatch(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Dispatch
            | EventKind::DispatchMesh
            | EventKind::DispatchRays
            | EventKind::DispatchGraph
    )
}

fn matching_events<'a>(
    frame: &'a Frame,
    filter: &crate::EventFilter,
    only_draws: bool,
) -> Vec<&'a Event> {
    frame
        .events
        .iter()
        .filter(|event| !only_draws || event.is_draw_like())
        .filter(|event| filter.matches(event))
        .collect()
}

pub fn events_text(
    frame: &Frame,
    filter: &crate::EventFilter,
    only_draws: bool,
    limit: Option<usize>,
    queue: impl Fn(u32) -> String,
    depend: impl Fn(&Event) -> Option<String>,
) -> String {
    let events = matching_events(frame, filter, only_draws);
    let mut listing = crate::listing::Listing::new("events", "event kind depth queue label")
        .limit(limit)
        .total(events.len());
    for event in &events {
        listing.row(|| {
            let queue = event.queue.map_or_else(|| "-".to_owned(), &queue);
            EventView::new(event).row(&queue, depend(event).as_deref())
        });
    }
    listing.text()
}

pub fn events_view(
    frame: &Frame,
    filter: &crate::EventFilter,
    only_draws: bool,
    limit: Option<usize>,
) -> EventsView {
    let matching = matching_events(frame, filter, only_draws);
    let total = matching.len();
    let events = matching
        .into_iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(EventView::new)
        .collect();
    EventsView {
        frame: frame.frame,
        total,
        events,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FrameView {
    pub frame: u32,
    pub events: usize,
    pub passes: usize,
    pub draws: usize,
    pub dispatches: usize,
    pub submissions: usize,
    pub presents: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presented: Option<u32>,
}

impl FrameView {
    pub fn from_query(query: &Frame, passes: usize, submissions: usize, presents: usize) -> Self {
        let draws = query
            .events
            .iter()
            .filter(|event| {
                event.kind == EventKind::Draw || event.kind == EventKind::ExecuteIndirect
            })
            .count();
        let dispatches = query
            .events
            .iter()
            .filter(|event| is_dispatch(event.kind))
            .count();
        Self {
            frame: query.frame,
            events: query.events.len(),
            passes,
            draws,
            dispatches,
            submissions,
            presents,
            presented: query.presented.map(|id| id.raw()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct FramesView {
    pub frames: Vec<FrameView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AttachmentView {
    pub resource: u32,
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub store: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolve: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

impl AttachmentView {
    pub fn new(resource: u32, role: impl Into<String>) -> Self {
        Self {
            resource,
            role: role.into(),
            load: None,
            store: None,
            resolve: None,
            format: None,
        }
    }

    pub fn with_load(mut self, load: Option<String>) -> Self {
        self.load = load;
        self
    }

    pub fn with_store(mut self, store: Option<String>) -> Self {
        self.store = store;
        self
    }

    pub fn with_resolve(mut self, resolve: Option<u32>) -> Self {
        self.resolve = resolve;
        self
    }

    pub fn with_format(mut self, format: Option<String>) -> Self {
        self.format = format;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PassView {
    pub event: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_event: Option<u32>,
    pub kind: &'static str,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentView>,
}

impl PassView {
    pub fn new(event: u32, kind: &'static str, label: impl Into<String>) -> Self {
        Self {
            event,
            end_event: None,
            kind,
            label: label.into(),
            depth: None,
            attachments: Vec::new(),
        }
    }

    pub fn with_depth(mut self, depth: Option<u32>) -> Self {
        self.depth = depth;
        self
    }

    pub fn with_attachments(mut self, attachments: Vec<AttachmentView>) -> Self {
        self.attachments = attachments;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PassesView {
    pub frame: u32,
    pub passes: Vec<PassView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ResourcesView {
    pub frame: u32,
    pub resources: Vec<ResourceInfo>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TimingView {
    pub frame: u32,
    #[serde(flatten)]
    pub timing: TimingInfo,
    pub total_nanoseconds: f64,
}

impl TimingView {
    pub fn new(frame: u32, timing: Option<TimingInfo>) -> Self {
        let timing = timing.unwrap_or_default();
        let total_nanoseconds = timing.total_nanoseconds();
        Self {
            frame,
            timing,
            total_nanoseconds,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationView {
    pub errors: usize,
    pub messages: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CounterBlockView {
    pub index: u32,
    pub count: u64,
    pub first_instruction: u32,
    pub instructions: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct CounterInstructionView {
    pub index: u32,
    pub block: u32,
    pub count: u64,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceLocationView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CounterSourceView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub line: u32,
    pub executions: u64,
    pub instructions: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ShaderInstrumentationView {
    pub frame: u32,
    pub event: u32,
    pub stage: String,
    pub pipeline: Option<u32>,
    pub shader: Option<u32>,
    pub shader_object: bool,
    pub group: Option<u32>,
    pub blocks: Vec<CounterBlockView>,
    pub instructions: Vec<CounterInstructionView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub source_lines: Vec<CounterSourceView>,
    pub validation: Option<ValidationView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace: Option<crate::view::ShaderTraceView>,
}

impl ShaderInstrumentationView {
    pub fn new(
        frame: u32,
        event: u32,
        stage: &'static str,
        pipeline: Option<u32>,
        shader: Option<u32>,
        shader_object: bool,
        group: Option<u32>,
        layout: &godray_shader::counts::Plan,
        counters: &godray_shader::counts::Counters,
    ) -> Self {
        let blocks = layout
            .blocks
            .iter()
            .map(|block| CounterBlockView {
                index: block.index,
                count: counters
                    .blocks
                    .get(block.index as usize)
                    .copied()
                    .unwrap_or_default(),
                first_instruction: block.first_instruction,
                instructions: block.instruction_count,
            })
            .collect();
        let instructions = layout
            .instructions
            .iter()
            .map(|instruction| CounterInstructionView {
                index: instruction.index,
                block: instruction.block,
                count: counters
                    .instructions
                    .get(instruction.index as usize)
                    .copied()
                    .unwrap_or_default(),
                text: instruction.text.clone(),
                source: instruction.source.as_ref().map(Into::into),
            })
            .collect();
        let source_lines = godray_shader::counts::source_executions(layout, counters)
            .into_iter()
            .map(|source| CounterSourceView {
                file: source.file,
                line: source.line,
                executions: source.executions,
                instructions: source.instructions,
            })
            .collect();
        Self {
            frame,
            event,
            stage: stage.to_owned(),
            pipeline,
            shader,
            shader_object,
            group,
            blocks,
            instructions,
            source_lines,
            validation: None,
            trace: None,
        }
    }

    pub fn with_validation(mut self, validation: Option<ValidationView>) -> Self {
        self.validation = validation;
        self
    }

    pub fn with_trace(mut self, trace: Option<crate::view::ShaderTraceView>) -> Self {
        self.trace = trace;
        self
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct InstrumentationMetricView {
    pub index: usize,
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct InstrumentationEventView {
    pub event: u32,
    pub kind: String,
    pub metrics: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct InstrumentationObjectView {
    pub id: u32,
    pub metric_count: u32,
    pub metrics: Vec<InstrumentationMetricView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct InstrumentationValueBlockView {
    pub result_index: u32,
    pub result_sub_index: u32,
    pub stages: String,
    pub basic_block_index: u32,
    pub counters: Vec<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct InstrumentationValueView {
    pub index: usize,
    pub instrumentation: u32,
    pub result: String,
    pub flags: u32,
    pub metric_count: u32,
    pub blocks: Vec<InstrumentationValueBlockView>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct InstrumentationView {
    pub frame: u32,
    pub metrics: Vec<InstrumentationMetricView>,
    pub events: Vec<InstrumentationEventView>,
    pub objects: Vec<InstrumentationObjectView>,
    pub values: Vec<InstrumentationValueView>,
    pub validation: Option<ValidationView>,
}

pub fn frames_text(view: &FramesView) -> String {
    use std::fmt::Write as _;

    if view.frames.is_empty() {
        return "frames 0\n".to_owned();
    }
    let mut out =
        String::from("frame events passes draws dispatches submissions presents presented\n");
    for row in &view.frames {
        let presented = row
            .presented
            .map_or_else(|| "-".to_owned(), |id| id.to_string());
        let _ = writeln!(
            out,
            "{} {} {} {} {} {} {} {presented}",
            row.frame,
            row.events,
            row.passes,
            row.draws,
            row.dispatches,
            row.submissions,
            row.presents
        );
    }
    out
}

pub fn passes_text(view: &PassesView) -> String {
    use std::fmt::Write as _;

    if view.passes.is_empty() {
        return format!("frame {} passes 0\n", view.frame);
    }
    let mut out = format!("frame {} passes {}\n", view.frame, view.passes.len());
    for (index, pass) in view.passes.iter().enumerate() {
        let _ = write!(
            out,
            "pass index={index} event={} kind={} attachments={} label={}",
            pass.event,
            pass.kind,
            pass.attachments.len(),
            crate::adapter::format::quote(&pass.label)
        );
        if let Some(end) = pass.end_event {
            let _ = write!(out, " end={end}");
        }
        if let Some(depth) = pass.depth {
            let _ = write!(out, " depth={depth}");
        }
        out.push('\n');
        for (attachment_index, attachment) in pass.attachments.iter().enumerate() {
            let _ = write!(
                out,
                "attachment pass={index} index={attachment_index} resource={} role={}",
                attachment.resource, attachment.role
            );
            if let Some(load) = &attachment.load {
                let _ = write!(out, " load={load}");
            }
            if let Some(store) = &attachment.store {
                let _ = write!(out, " store={store}");
            }
            if let Some(resolve) = attachment.resolve {
                let _ = write!(out, " resolve={resolve}");
            }
            if let Some(format) = &attachment.format {
                let _ = write!(out, " format={format}");
            }
            out.push('\n');
        }
    }
    out
}
