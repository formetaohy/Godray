use serde::Serialize;

use godray_shader::debug::SourceLocation;
use godray_shader::message::{Message, MessageInvocation, MessageSite};
use godray_shader::trace::{Invocation, ScalarValue, Trace, TraceEvent, TraceMemory, TraceRecord};

use crate::view::ValidationView;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SourceLocationView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub line: u32,
    pub column: u32,
}

impl From<&SourceLocation> for SourceLocationView {
    fn from(location: &SourceLocation) -> Self {
        Self {
            file: location.file.clone(),
            line: location.line,
            column: location.column,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ScalarValueView {
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
}

impl From<&ScalarValue> for ScalarValueView {
    fn from(value: &ScalarValue) -> Self {
        match value {
            ScalarValue::Bool(value) => Self::Bool(*value),
            ScalarValue::Int16(value) => Self::Int(i64::from(*value)),
            ScalarValue::Uint16(value) => Self::Uint(u64::from(*value)),
            ScalarValue::Int32(value) => Self::Int(i64::from(*value)),
            ScalarValue::Uint32(value) => Self::Uint(u64::from(*value)),
            ScalarValue::Float16(value) => Self::Float(f64::from(*value)),
            ScalarValue::Float32(value) => Self::Float(f64::from(*value)),
            ScalarValue::Int64(value) => Self::Int(*value),
            ScalarValue::Uint64(value) => Self::Uint(*value),
            ScalarValue::Float64(value) => Self::Float(*value),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum InvocationView {
    Vertex {
        vertex: u32,
        instance: u32,
    },
    TessellationControl {
        patch: u32,
        vertex: u32,
    },
    TessellationEvaluation {
        patch: u32,
        coord: [f32; 3],
    },
    Geometry {
        primitive: u32,
        invocation: u32,
    },
    Fragment {
        x: u32,
        y: u32,
    },
    Compute {
        x: u32,
        y: u32,
        z: u32,
    },
    Task {
        x: u32,
        y: u32,
        z: u32,
    },
    Mesh {
        x: u32,
        y: u32,
        z: u32,
    },
    Object {
        x: u32,
        y: u32,
        z: u32,
    },
    Tile {
        x: u32,
        y: u32,
        z: u32,
    },
    Ray {
        stage: String,
        x: u32,
        y: u32,
        z: u32,
    },
}

impl From<Invocation> for InvocationView {
    fn from(invocation: Invocation) -> Self {
        match invocation {
            Invocation::Vertex { vertex, instance } => Self::Vertex { vertex, instance },
            Invocation::TessellationControl { patch, vertex } => {
                Self::TessellationControl { patch, vertex }
            }
            Invocation::TessellationEvaluation { patch, coord } => {
                Self::TessellationEvaluation { patch, coord }
            }
            Invocation::Geometry {
                primitive,
                invocation,
            } => Self::Geometry {
                primitive,
                invocation,
            },
            Invocation::Fragment { x, y } => Self::Fragment { x, y },
            Invocation::Compute { x, y, z } => Self::Compute { x, y, z },
            Invocation::Task { x, y, z } => Self::Task { x, y, z },
            Invocation::Mesh { x, y, z } => Self::Mesh { x, y, z },
            Invocation::Object { x, y, z } => Self::Object { x, y, z },
            Invocation::Tile { x, y, z } => Self::Tile { x, y, z },
            Invocation::Ray { stage, x, y, z } => Self::Ray {
                stage: stage.name().to_owned(),
                x,
                y,
                z,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BarrierSignatureView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_scope: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_scope: Option<u32>,
    pub semantics: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TracePointView {
    pub result_id: u32,
    pub instruction: String,
    pub kind: String,
    pub components: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subgroup: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceLocationView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShaderTraceRecordView {
    pub index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invocation: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instruction: Option<String>,
    pub values: Vec<ScalarValueView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub barrier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub barrier_signature: Option<BarrierSignatureView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceLocationView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TraceSimulationPhaseView {
    pub index: u32,
    pub invocations: Vec<u32>,
    pub records: Vec<usize>,
    pub barriers: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TraceSimulationSubgroupView {
    pub id: u32,
    pub invocations: Vec<u32>,
    pub lanes: Vec<(u32, u32)>,
    pub operations: usize,
    pub verified: usize,
    pub consistent: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TraceSimulationView {
    pub invocations: Vec<u32>,
    pub consistent: bool,
    pub phases: Vec<TraceSimulationPhaseView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subgroups: Vec<TraceSimulationSubgroupView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShaderTraceView {
    pub pipeline: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shader: Option<u32>,
    pub shader_object: bool,
    pub stage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invocation: Option<InvocationView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workgroup: Option<[u32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub simulation: Option<TraceSimulationView>,
    pub points: Vec<TracePointView>,
    pub records: Vec<ShaderTraceRecordView>,
    pub capacity: u32,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<ValidationView>,
}

fn trace_record_view(
    index: usize,
    record: &TraceRecord,
    points: &[godray_shader::trace::TracePoint],
) -> ShaderTraceRecordView {
    match &record.event {
        TraceEvent::Point { point, values } => {
            let descriptor = &points[*point as usize];
            let values: Vec<ScalarValueView> = values.iter().map(Into::into).collect();
            let description = values_text(values.as_slice());
            ShaderTraceRecordView {
                index: index + 1,
                invocation: record.invocation,
                point: Some(*point),
                instruction: Some(descriptor.instruction.clone()),
                values,
                description: Some(description),
                barrier: None,
                barrier_signature: None,
                memory: (descriptor.memory != TraceMemory::Register)
                    .then(|| descriptor.memory.name().to_owned()),
                access: (descriptor.access != godray_shader::trace::TraceAccess::Value)
                    .then(|| descriptor.access.name().to_owned()),
                source: descriptor.source.as_ref().map(Into::into),
            }
        }
        TraceEvent::Barrier { kind, signature } => ShaderTraceRecordView {
            index: index + 1,
            invocation: record.invocation,
            point: None,
            instruction: None,
            values: Vec::new(),
            description: None,
            barrier: Some(kind.name().to_owned()),
            barrier_signature: (signature != &godray_shader::trace::BarrierSignature::default())
                .then_some(BarrierSignatureView {
                    execution_scope: signature.execution_scope,
                    memory_scope: signature.memory_scope,
                    semantics: signature.semantics,
                }),
            memory: None,
            access: None,
            source: None,
        },
    }
}

fn values_text(values: &[ScalarValueView]) -> String {
    values
        .iter()
        .map(|value| match value {
            ScalarValueView::Bool(value) => value.to_string(),
            ScalarValueView::Int(value) => value.to_string(),
            ScalarValueView::Uint(value) => value.to_string(),
            ScalarValueView::Float(value) => crate::adapter::format::short(*value),
        })
        .collect::<Vec<_>>()
        .join(",")
}

impl ShaderTraceView {
    pub fn new(trace: &Trace, validation: Option<&godray_replay::ValidationReport>) -> Self {
        let points: Vec<TracePointView> = trace
            .points
            .iter()
            .map(|point| TracePointView {
                result_id: point.result_id,
                instruction: point.instruction.clone(),
                kind: point.kind.name().to_owned(),
                components: point.components,
                memory: (point.memory != godray_shader::trace::TraceMemory::Register)
                    .then(|| point.memory.name().to_owned()),
                access: (point.access != godray_shader::trace::TraceAccess::Value)
                    .then(|| point.access.name().to_owned()),
                role: (point.role != godray_shader::trace::TraceRole::Value).then(|| {
                    match point.role {
                        godray_shader::trace::TraceRole::Value => "value",
                        godray_shader::trace::TraceRole::SubgroupLane => "subgroup-lane",
                    }
                    .to_owned()
                }),
                subgroup: point
                    .subgroup
                    .map(|operation| operation.op.name().to_owned()),
                source: point.source.as_ref().map(Into::into),
            })
            .collect();
        let records = trace
            .records
            .iter()
            .enumerate()
            .map(|(index, record)| trace_record_view(index, record, &trace.points))
            .collect();
        let simulation = trace.simulate().map(|simulation| TraceSimulationView {
            invocations: simulation.invocations,
            consistent: simulation.consistent,
            phases: simulation
                .phases
                .into_iter()
                .map(|phase| TraceSimulationPhaseView {
                    index: phase.index,
                    invocations: phase.invocations,
                    records: phase.records,
                    barriers: phase.barriers,
                })
                .collect(),
            diagnostics: simulation.diagnostics,
            subgroups: simulation
                .subgroups
                .into_iter()
                .map(|subgroup| TraceSimulationSubgroupView {
                    id: subgroup.id,
                    invocations: subgroup.invocations,
                    lanes: subgroup.lanes,
                    operations: subgroup.operations,
                    verified: subgroup.verified,
                    consistent: subgroup.consistent,
                    diagnostics: subgroup.diagnostics,
                })
                .collect(),
        });
        Self {
            pipeline: trace.pipeline.raw(),
            shader: (!trace.shader_object).then_some(trace.shader.raw()),
            shader_object: trace.shader_object,
            stage: trace.stage.name().to_owned(),
            group: trace.group,
            invocation: trace.scope.invocation().map(Into::into),
            workgroup: trace.scope.workgroup(),
            simulation,
            points,
            records,
            capacity: trace.capacity,
            truncated: trace.truncated,
            validation: validation.map(validation_view),
        }
    }

    pub fn from_trace(trace: &Trace) -> Self {
        Self::new(trace, None)
    }

    pub fn with_validation(mut self, validation: Option<ValidationView>) -> Self {
        self.validation = validation;
        self
    }

    pub fn with_source_filter(mut self, filters: &[godray_shader::debug::SourceFilter]) -> Self {
        if filters.is_empty() {
            return self;
        }
        let mut mapping: Vec<Option<usize>> = Vec::with_capacity(self.records.len());
        let mut kept = Vec::with_capacity(self.records.len());
        for record in self.records.drain(..) {
            let keep = match &record.barrier {
                Some(_) => true,
                None => record.source.as_ref().is_some_and(|source| {
                    filters
                        .iter()
                        .any(|filter| filter.matches_parts(source.file.as_deref(), source.line))
                }),
            };
            if keep {
                mapping.push(Some(kept.len()));
                kept.push(record);
            } else {
                mapping.push(None);
            }
        }
        for (index, record) in kept.iter_mut().enumerate() {
            record.index = index + 1;
        }
        self.records = kept;
        if let Some(simulation) = self.simulation.as_mut() {
            for phase in &mut simulation.phases {
                phase.records = phase
                    .records
                    .iter()
                    .filter_map(|index| mapping.get(*index).copied().flatten())
                    .collect();
            }
        }
        self
    }
}

pub fn validation_view(report: &godray_replay::ValidationReport) -> ValidationView {
    ValidationView {
        errors: report.errors(),
        messages: report.messages.clone(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MessageArgumentView {
    pub kind: String,
    pub components: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MessageSiteView {
    pub site: u32,
    pub stage: String,
    pub format: String,
    pub arguments: Vec<MessageArgumentView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceLocationView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum MessageInvocationView {
    Vertex { vertex: u32, instance: u32 },
    TessellationControl { patch: u32, vertex: u32 },
    TessellationEvaluation { patch: u32, coord: [f32; 3] },
    Geometry { primitive: u32, invocation: u32 },
    Fragment { x: f32, y: f32 },
    Global { x: u32, y: u32, z: u32 },
    Ray { x: u32, y: u32, z: u32 },
}

impl From<MessageInvocation> for MessageInvocationView {
    fn from(invocation: MessageInvocation) -> Self {
        match invocation {
            MessageInvocation::Vertex { vertex, instance } => Self::Vertex { vertex, instance },
            MessageInvocation::TessellationControl { patch, vertex } => {
                Self::TessellationControl { patch, vertex }
            }
            MessageInvocation::TessellationEvaluation { patch, coord } => {
                Self::TessellationEvaluation { patch, coord }
            }
            MessageInvocation::Geometry {
                primitive,
                invocation,
            } => Self::Geometry {
                primitive,
                invocation,
            },
            MessageInvocation::Fragment { x, y } => Self::Fragment { x, y },
            MessageInvocation::Global { x, y, z } => Self::Global { x, y, z },
            MessageInvocation::Ray { x, y, z } => Self::Ray { x, y, z },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MessageRecordView {
    pub index: usize,
    pub site: u32,
    pub stage: String,
    pub invocation: MessageInvocationView,
    pub invocation_description: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MessagesView {
    pub event: u32,
    pub pipeline: u32,
    pub shader_object: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    pub sites: Vec<MessageSiteView>,
    pub records: Vec<MessageRecordView>,
    pub capacity: u32,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<ValidationView>,
}

impl MessagesView {
    pub fn new(
        event: u32,
        pipeline: u32,
        shader_object: bool,
        group: Option<u32>,
        sites: &[MessageSite],
        records: &[Message],
        capacity: u32,
        truncated: bool,
        validation: Option<&godray_replay::ValidationReport>,
    ) -> Self {
        Self {
            event,
            pipeline,
            shader_object,
            group,
            sites: sites.iter().map(site_view).collect(),
            records: records.iter().enumerate().map(record_view).collect(),
            capacity,
            truncated,
            validation: validation.map(validation_view),
        }
    }

    pub fn with_validation(mut self, validation: Option<ValidationView>) -> Self {
        self.validation = validation;
        self
    }
}

fn site_view(site: &MessageSite) -> MessageSiteView {
    MessageSiteView {
        site: site.site,
        stage: site.stage.name().to_owned(),
        format: site.format.clone(),
        arguments: site
            .arguments
            .iter()
            .map(|argument| MessageArgumentView {
                kind: argument.kind.name().to_owned(),
                components: argument.components,
            })
            .collect(),
        source: site.source.as_ref().map(Into::into),
    }
}

fn record_view((index, message): (usize, &Message)) -> MessageRecordView {
    MessageRecordView {
        index: index + 1,
        site: message.site,
        stage: message.stage.name().to_owned(),
        invocation: message.invocation.into(),
        invocation_description: message.invocation.describe(),
        text: message.text.clone(),
    }
}
