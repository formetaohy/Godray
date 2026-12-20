use serde::Serialize;

use lampas_shader::debug::SourceLocation;
use lampas_shader::message::{Message, MessageInvocation, MessageSite};
use lampas_shader::trace::{Invocation, ScalarValue, Trace};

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

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TracePointView {
    pub result_id: u32,
    pub instruction: String,
    pub kind: String,
    pub components: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceLocationView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShaderTraceRecordView {
    pub index: usize,
    pub point: u32,
    pub instruction: String,
    pub values: Vec<ScalarValueView>,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceLocationView>,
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
    pub invocation: InvocationView,
    pub points: Vec<TracePointView>,
    pub records: Vec<ShaderTraceRecordView>,
    pub capacity: u32,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<ValidationView>,
}

impl ShaderTraceView {
    pub fn new(trace: &Trace, validation: Option<&lampas_replay::ValidationReport>) -> Self {
        let points: Vec<TracePointView> = trace
            .points
            .iter()
            .map(|point| TracePointView {
                result_id: point.result_id,
                instruction: point.instruction.clone(),
                kind: point.kind.name().to_owned(),
                components: point.components,
                source: point.source.as_ref().map(Into::into),
            })
            .collect();
        let records = trace
            .records
            .iter()
            .enumerate()
            .map(|(index, record)| {
                let point = &trace.points[record.point as usize];
                let values: Vec<ScalarValueView> = record.values.iter().map(Into::into).collect();
                let description = record
                    .values
                    .iter()
                    .map(scalar_text)
                    .collect::<Vec<_>>()
                    .join(",");
                ShaderTraceRecordView {
                    index: index + 1,
                    point: record.point,
                    instruction: point.instruction.clone(),
                    values,
                    description,
                    source: point.source.as_ref().map(Into::into),
                }
            })
            .collect();
        Self {
            pipeline: trace.pipeline.raw(),
            shader: (!trace.shader_object).then_some(trace.shader.raw()),
            shader_object: trace.shader_object,
            stage: trace.stage.name().to_owned(),
            group: trace.group,
            invocation: trace.invocation.into(),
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

    pub fn with_source_filter(mut self, filters: &[lampas_shader::debug::SourceFilter]) -> Self {
        if filters.is_empty() {
            return self;
        }
        self.records.retain(|record| {
            record.source.as_ref().is_some_and(|source| {
                filters
                    .iter()
                    .any(|filter| filter.matches_parts(source.file.as_deref(), source.line))
            })
        });
        for (index, record) in self.records.iter_mut().enumerate() {
            record.index = index + 1;
        }
        self
    }
}

pub fn validation_view(report: &lampas_replay::ValidationReport) -> ValidationView {
    ValidationView {
        errors: report.errors(),
        messages: report.messages.clone(),
    }
}

fn scalar_text(value: &ScalarValue) -> String {
    match value {
        ScalarValue::Bool(value) => value.to_string(),
        ScalarValue::Int16(value) => value.to_string(),
        ScalarValue::Uint16(value) => value.to_string(),
        ScalarValue::Int32(value) => value.to_string(),
        ScalarValue::Uint32(value) => value.to_string(),
        ScalarValue::Float16(value) => value.to_string(),
        ScalarValue::Float32(value) => value.to_string(),
        ScalarValue::Int64(value) => value.to_string(),
        ScalarValue::Uint64(value) => value.to_string(),
        ScalarValue::Float64(value) => value.to_string(),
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
        validation: Option<&lampas_replay::ValidationReport>,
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
