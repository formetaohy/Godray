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
pub use calls::{CallView, CallsView};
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

pub fn events_view(
    frame: &Frame,
    filter: &crate::EventFilter,
    only_draws: bool,
    limit: Option<usize>,
) -> EventsView {
    let matching: Vec<&Event> = frame
        .events
        .iter()
        .filter(|event| !only_draws || is_draw(event.kind))
        .filter(|event| filter.matches(event))
        .collect();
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
        layout: &lampas_shader::counts::Plan,
        counters: &lampas_shader::counts::Counters,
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
        let source_lines = lampas_shader::counts::source_executions(layout, counters)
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::event::{AccessFilter, EventFilter, EventKindFilter};
    use crate::frame::{Event, EventKind, Frame, ResourceAccess};
    use lampas_core::ObjectId;

    fn sample_frame() -> Frame {
        let target = ObjectId::from_raw(4);
        let mut draw = Event::new(2, EventKind::Draw, "draw indexed".to_owned())
            .with_draw(DrawParameters::direct(0, 3, 2, 0, 1, 0, 0))
            .with_pipeline(Some(ObjectId::from_raw(9)))
            .with_execution(1, 0, 7);
        draw.accesses.push(ResourceAccess {
            resource: target,
            access: crate::Access::Write,
        });
        Frame {
            frame: 3,
            events: vec![
                Event::new(1, EventKind::Clear, "clear".to_owned()),
                draw,
                Event::new(3, EventKind::Dispatch, "dispatch".to_owned()),
                Event::new(4, EventKind::Copy, "copy".to_owned()),
            ],
            resources: BTreeMap::new(),
            presented: Some(target),
        }
    }

    #[test]
    fn events_view_filters_draws_and_applies_limits() {
        let frame = sample_frame();
        let empty = EventFilter::default();
        let all = events_view(&frame, &empty, false, None);
        assert_eq!(all.frame, 3);
        assert_eq!(all.total, 4);
        assert_eq!(all.events.len(), 4);
        let draws = events_view(&frame, &empty, true, None);
        assert_eq!(draws.total, 2);
        assert_eq!(draws.events[0].id, 2);
        assert_eq!(draws.events[0].pipeline, Some(9));
        assert_eq!(draws.events[0].depth, Some(1));
        assert_eq!(draws.events[0].submission, Some(7));
        assert_eq!(draws.events[0].draw.as_ref().unwrap().index_count, 3);
        assert_eq!(draws.events[0].accesses[0].resource, 4);
        assert_eq!(draws.events[1].kind, "dispatch");
        let limited = events_view(&frame, &empty, true, Some(1));
        assert_eq!(limited.total, 2);
        assert_eq!(limited.events.len(), 1);
        assert_eq!(limited.events[0].id, 2);
        let filtered = EventFilter {
            kinds: vec![EventKindFilter::parse("dispatch").unwrap()],
            from: Some(3),
            to: Some(4),
            ..Default::default()
        };
        let result = events_view(&frame, &filtered, false, None);
        assert_eq!(result.total, 1);
        assert_eq!(result.events[0].id, 3);
        let by_resource = EventFilter {
            resources: vec![4],
            access: Some(AccessFilter::Write),
            ..Default::default()
        };
        let result = events_view(&frame, &by_resource, false, None);
        assert_eq!(result.total, 1);
        assert_eq!(result.events[0].id, 2);
        let read_only = EventFilter {
            resources: vec![4],
            access: Some(AccessFilter::Read),
            ..Default::default()
        };
        assert_eq!(events_view(&frame, &read_only, false, None).total, 0);
        let by_text = EventFilter {
            find: Some("INDEXED".to_owned()),
            ..Default::default()
        };
        let result = events_view(&frame, &by_text, false, None);
        assert_eq!(result.total, 1);
        assert_eq!(result.events[0].id, 2);
    }

    #[test]
    fn frames_and_passes_text_cover_empty_and_populated_views() {
        let frame = sample_frame();
        let row = FrameView::from_query(&frame, 2, 1, 1);
        assert_eq!(row.events, 4);
        assert_eq!(row.passes, 2);
        assert_eq!(row.draws, 1);
        assert_eq!(row.dispatches, 1);
        assert_eq!(row.presented, Some(4));
        let frames = FramesView { frames: vec![row] };
        let text = frames_text(&frames);
        assert!(
            text.starts_with(
                "frame events passes draws dispatches submissions presents presented\n"
            )
        );
        assert!(text.contains("3 4 2 1 1 1 1 4"), "{text}");
        assert_eq!(frames_text(&FramesView::default()), "frames 0\n");
        let passes = PassesView {
            frame: 3,
            passes: vec![
                PassView::new(1, "render-pass", "RenderPass (4)")
                    .with_depth(Some(1))
                    .with_attachments(vec![
                        AttachmentView::new(4, "color")
                            .with_load(Some("clear".to_owned()))
                            .with_store(Some("store".to_owned()))
                            .with_format(Some("R32G32B32A32_SFLOAT".to_owned())),
                    ]),
            ],
        };
        let text = passes_text(&passes);
        assert!(text.contains("frame 3 passes 1\n"), "{text}");
        assert!(
            text.contains(
                "pass index=0 event=1 kind=render-pass attachments=1 label=\"RenderPass (4)\" depth=1"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "attachment pass=0 index=0 resource=4 role=color load=clear store=store format=R32G32B32A32_SFLOAT"
            ),
            "{text}"
        );
        assert_eq!(
            passes_text(&PassesView {
                frame: 3,
                passes: Vec::new()
            }),
            "frame 3 passes 0\n"
        );
    }
}
