use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_model::capability::CapabilityDiagnostic;

pub use godray_model::direct3d::GraphicsPipelineVariant as ReplayVariantKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplayVariant {
    pub event: u32,
    pub kind: ReplayVariantKind,
}

#[derive(Clone, Debug, Default)]
pub struct ReplayOptions {
    pub compare: bool,
    pub validate: bool,
    pub boundary: Option<u32>,
    pub readback: Vec<ObjectId>,
    pub variant: Option<ReplayVariant>,
    pub state: godray_model::StateOverride,
    pub image_compare: Option<godray_image::ImageCompareOptions>,
}

#[derive(Clone, Debug, Default)]
pub struct ReplayOutcome {
    pub comparison: Comparison,
    pub readback: BTreeMap<ObjectId, Vec<u8>>,
}

pub type ReplayReadbacks = Vec<BTreeMap<ObjectId, Vec<u8>>>;

#[derive(Clone, Debug)]
pub struct PixelProbeTarget {
    pub resource: ObjectId,
    pub subresource: u32,
    pub x: u32,
    pub y: u32,
}

#[derive(Clone, Debug)]
pub struct PixelProbeEvent {
    pub event: u32,
    pub targets: Vec<PixelProbeTarget>,
    pub variants: Vec<ReplayVariantKind>,
}

#[derive(Clone, Debug, Default)]
pub struct PixelProbeOutcome {
    pub pixels: BTreeMap<(u32, ObjectId), Vec<u8>>,
    pub variants: BTreeMap<u32, Vec<PixelVariantPixels>>,
}

#[derive(Clone, Debug)]
pub struct PixelVariantPixels {
    pub kind: ReplayVariantKind,
    pub pixels: BTreeMap<ObjectId, Vec<u8>>,
}

pub const INSTRUMENTATION_METRICS: [(&str, &str); 11] = [
    ("iaVertices", "Input assembler vertices"),
    ("iaPrimitives", "Input assembler primitives"),
    ("vsInvocations", "Vertex shader invocations"),
    ("gsInvocations", "Geometry shader invocations"),
    ("gsPrimitives", "Geometry shader primitives"),
    ("cInvocations", "Clipper invocations"),
    ("cPrimitives", "Clipper primitives"),
    ("psInvocations", "Pixel shader invocations"),
    ("hsInvocations", "Hull shader invocations"),
    ("dsInvocations", "Domain shader invocations"),
    ("csInvocations", "Compute shader invocations"),
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstrumentationEvent {
    pub event: u32,
    pub kind: &'static str,
    pub metrics: [u64; 11],
}

#[derive(Clone, Debug, Default)]
pub struct InstrumentationReport {
    pub frame: u32,
    pub events: Vec<InstrumentationEvent>,
    pub validation: Option<ValidationReport>,
}

#[derive(Clone, Debug)]
pub struct ShaderMessages {
    pub event: u32,
    pub pipeline: ObjectId,
    pub sites: Vec<godray_shader::message::MessageSite>,
    pub records: Vec<godray_shader::message::Message>,
    pub capacity: u32,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct D3D11ShaderInstrumentationReport {
    pub shader: ObjectId,
    pub stage: godray_shader::trace::TraceStage,
    pub layout: godray_shader::counts::Plan,
    pub counters: godray_shader::counts::Counters,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderInstrumentationReport {
    pub pipeline: ObjectId,
    pub stage: godray_shader::trace::TraceStage,
    pub layout: godray_shader::counts::Plan,
    pub counters: godray_shader::counts::Counters,
}

#[derive(Clone, Debug, Default)]
pub struct ValidationReport {
    pub messages: Vec<String>,
    pub errors: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ComparisonDifference {
    pub resource: u32,
    pub differing: u64,
    pub compared: u64,
    pub max_difference: u8,
    pub within_atomic_tolerance: bool,
    pub first_difference: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub resources: usize,
    pub bytes: u64,
    pub differing: u64,
    pub tolerated: u64,
    pub differing_resources: Vec<u32>,
    pub differences: Vec<ComparisonDifference>,
    pub images: Vec<godray_image::ImageDifferenceRecord>,
    pub identical: bool,
    pub proven: bool,
    pub validation: Option<ValidationReport>,
    pub warnings: Vec<String>,
    pub capabilities: Vec<CapabilityDiagnostic>,
}

#[derive(Clone, Debug, Default)]
pub struct ProfilePhase {
    pub name: &'static str,
    pub nanos: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StreamPrimitiveKind {
    Point,
    Line,
    Triangle,
}

impl StreamPrimitiveKind {
    pub fn vertices(self) -> u32 {
        match self {
            StreamPrimitiveKind::Point => 1,
            StreamPrimitiveKind::Line => 2,
            StreamPrimitiveKind::Triangle => 3,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StreamPrimitive {
    pub kind: StreamPrimitiveKind,
    pub strip: bool,
}

#[derive(Clone, Debug)]
pub struct MeshCapture {
    pub stride: u32,
    pub vertices: u32,
    pub bytes: Vec<u8>,
    pub signature: godray_shader::dxbc::signature::Signature,
    pub layout: godray_shader::dxbc::signature::StreamOutputLayout,
    pub primitive: StreamPrimitive,
    pub vertices_per_instance: u64,
    pub instances: u32,
    pub topology: u32,
    pub tessellated: bool,
    pub stage: &'static str,
    pub cage_control_points: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub frame: u32,
    pub phases: Vec<ProfilePhase>,
    pub commands: usize,
    pub resources: usize,
    pub submissions: usize,
    pub total_nanos: u64,
    pub validation: Option<ValidationReport>,
    pub samples: Option<Vec<godray_model::profile::ProfileSample>>,
    pub diagnostics: Vec<String>,
}
