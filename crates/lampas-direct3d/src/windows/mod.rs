#[cfg(windows)]
mod inject;

#[cfg(windows)]
mod agility;
#[cfg(windows)]
mod barrier;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod d3d11;
#[cfg(windows)]
mod dxc;
#[cfg(windows)]
mod export;
#[cfg(windows)]
mod mesh;
#[cfg(windows)]
mod multisample;
#[cfg(windows)]
mod reflection;
#[cfg(windows)]
mod replay;
pub mod root_signature;
#[cfg(windows)]
mod runtime;
#[cfg(windows)]
mod shader;
#[cfg(windows)]
mod texture;
#[cfg(windows)]
mod trace;
#[cfg(windows)]
mod translate;
#[cfg(windows)]
mod video;
#[cfg(windows)]
mod video_encode;
#[cfg(windows)]
mod write;

#[cfg(windows)]
pub use capture::lampas_direct3d_attach;
#[cfg(windows)]
pub use d3d11::{
    capture_mesh as capture_mesh_d3d11, capture_meshes as capture_meshes_d3d11,
    dynamic_access as dynamic_access_d3d11, dynamic_access_frame as dynamic_access_frame_d3d11,
    instrumentation as instrumentation_d3d11, mesh as mesh_d3d11, messages as messages_d3d11,
    profile as profile_d3d11, read_stream_output_vertices as read_stream_output_vertices_d3d11,
    replay as replay_d3d11, shader_instrumentation as shader_instrumentation_d3d11,
    shader_trace as shader_trace_d3d11, shader_trace_scope as shader_trace_scope_d3d11,
    stream_output_vertices as stream_output_vertices_d3d11,
};
#[cfg(windows)]
pub use inject::spawn_captured;
#[cfg(windows)]
#[cfg(windows)]
pub use mesh::{
    GenericProgramExport, MeshDrawPlan, MeshExtraction, MeshPlan, MeshShaderExtraction,
    MeshShaderPlan, MeshTarget, MirrorStage, TessellationPlan,
};
#[cfg(windows)]
pub use reflection::reflect_shader as reflect_d3d12_shader;
#[cfg(windows)]
pub use replay::{
    Comparison, ComparisonDifference, Profile, ProfilePhase, ShaderInstrumentationReport,
    ValidationReport, dynamic_access, dynamic_access_frame, instrumentation, mesh_capture,
    mesh_shader_capture, messages, profile, replay, shader_instrumentation, shader_trace,
    shader_trace_scope,
};
#[cfg(windows)]
pub use shader::disassemble_dxil;

use std::collections::BTreeMap;
#[cfg(windows)]
use std::sync::atomic::{AtomicU8, Ordering};

use lampas_core::ObjectId;
#[cfg(not(windows))]
use lampas_model::capability::CapabilityDiagnostic;

#[cfg(windows)]
pub(super) const CAPTURE_API_DIRECT3D12: u8 = 1;
#[cfg(windows)]
pub(super) const CAPTURE_API_DIRECT3D11: u8 = 2;
#[cfg(windows)]
static CAPTURE_API: AtomicU8 = AtomicU8::new(0);

#[cfg(windows)]
pub(super) fn claim_capture_api(api: u8) -> bool {
    match CAPTURE_API.compare_exchange(0, api, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => true,
        Err(current) => current == api,
    }
}

pub use lampas_model::direct3d::GraphicsPipelineVariant as ReplayVariantKind;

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
    pub state: lampas_model::StateOverride,
    pub image_compare: Option<lampas_image::ImageCompareOptions>,
}

#[derive(Clone, Debug, Default)]
pub struct ReplayOutcome {
    pub comparison: Comparison,
    pub readback: BTreeMap<ObjectId, Vec<u8>>,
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
    pub sites: Vec<lampas_shader::message::MessageSite>,
    pub records: Vec<lampas_shader::message::Message>,
    pub capacity: u32,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct D3D11ShaderInstrumentationReport {
    pub shader: ObjectId,
    pub stage: lampas_shader::trace::TraceStage,
    pub layout: lampas_shader::counts::Plan,
    pub counters: lampas_shader::counts::Counters,
}

#[cfg(not(windows))]
pub fn spawn_captured(
    command: &mut std::process::Command,
    _library: &std::path::Path,
) -> Result<std::process::Child, crate::file::Error> {
    command.spawn().map_err(crate::file::Error::Io)
}

#[cfg(not(windows))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderInstrumentationReport {
    pub pipeline: ObjectId,
    pub stage: lampas_shader::trace::TraceStage,
    pub layout: lampas_shader::counts::Plan,
    pub counters: lampas_shader::counts::Counters,
}

#[cfg(not(windows))]
pub fn shader_instrumentation(
    _capture: &crate::file::Capture,
    _frame: u32,
    _event: u32,
    _stage: lampas_shader::trace::TraceStage,
    _export: Option<&str>,
    _validate: bool,
) -> Result<ShaderInstrumentationReport, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 shader instrumentation is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
#[derive(Clone, Debug, Default)]
pub struct ValidationReport {
    pub messages: Vec<String>,
    pub errors: usize,
}

#[cfg(not(windows))]
#[derive(Clone, Debug, Default)]
pub struct ComparisonDifference {
    pub resource: u32,
    pub differing: u64,
    pub compared: u64,
    pub max_difference: u8,
    pub first_difference: u64,
}

#[cfg(not(windows))]
#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub resources: usize,
    pub bytes: u64,
    pub differing: u64,
    pub tolerated: u64,
    pub differing_resources: Vec<u32>,
    pub differences: Vec<ComparisonDifference>,
    pub images: Vec<lampas_image::ImageDifferenceRecord>,
    pub identical: bool,
    pub proven: bool,
    pub validation: Option<ValidationReport>,
    pub warnings: Vec<String>,
    pub capabilities: Vec<CapabilityDiagnostic>,
}

#[cfg(not(windows))]
#[derive(Clone, Debug, Default)]
pub struct ProfilePhase {
    pub name: &'static str,
    pub nanos: u64,
}

#[cfg(not(windows))]
#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub frame: u32,
    pub phases: Vec<ProfilePhase>,
    pub commands: usize,
    pub resources: usize,
    pub submissions: usize,
    pub total_nanos: u64,
    pub validation: Option<ValidationReport>,
    pub samples: Option<Vec<lampas_model::profile::ProfileSample>>,
    pub diagnostics: Vec<String>,
}

#[cfg(not(windows))]
pub fn instrumentation(
    _capture: &crate::file::Capture,
    _frame: u32,
    _validate: bool,
) -> Result<InstrumentationReport, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn profile(
    _capture: &crate::file::Capture,
    _frame: u32,
    _validate: bool,
    _counters: bool,
) -> Result<Profile, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn disassemble_dxil(_code: &[u8]) -> Result<String, String> {
    Err("Direct3D 12 shader disassembly is only available on Windows".to_owned())
}

#[cfg(not(windows))]
pub fn replay(
    _capture: &crate::file::Capture,
    _frame: u32,
    _options: &ReplayOptions,
) -> Result<ReplayOutcome, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn profile_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _validate: bool,
    _counters: bool,
) -> Result<Profile, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub use read_stream_output_vertices as read_stream_output_vertices_d3d11;

#[cfg(not(windows))]
pub fn read_stream_output_vertices(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _event: u32,
    _validate: bool,
) -> Result<std::collections::BTreeMap<lampas_core::ObjectId, u64>, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn stream_output_vertices_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _validate: bool,
    _commands: &[lampas_model::direct3d11::Command],
) -> Result<std::collections::BTreeMap<lampas_core::ObjectId, u64>, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn replay_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _options: &ReplayOptions,
) -> Result<ReplayOutcome, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 replay is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn shader_trace_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _event: u32,
    _stage: lampas_model::direct3d11::ShaderStage,
    _invocation: lampas_shader::trace::Invocation,
    _validate: bool,
    _capacity: u32,
) -> Result<lampas_shader::trace::Trace, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 shader trace is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn shader_trace_scope_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _event: u32,
    _stage: lampas_model::direct3d11::ShaderStage,
    _scope: lampas_shader::trace::TraceScope,
    _validate: bool,
    _capacity: u32,
) -> Result<lampas_shader::trace::Trace, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 shader trace is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn dynamic_access_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _event: u32,
    _validate: bool,
) -> Result<lampas_shader::access_trace::DynamicAccess, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 dynamic shader access tracing is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn dynamic_access_frame_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _validate: bool,
) -> Result<
    std::collections::BTreeMap<u32, lampas_shader::access_trace::DynamicAccess>,
    crate::file::Error,
> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 dynamic shader access tracing is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn messages_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _event: u32,
    _stage: Option<lampas_model::direct3d11::ShaderStage>,
    _validate: bool,
    _capacity: u32,
) -> Result<ShaderMessages, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 shader messages are only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn instrumentation_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _validate: bool,
) -> Result<InstrumentationReport, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 instrumentation is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn shader_instrumentation_d3d11(
    _capture: &crate::d3d11::Capture,
    _frame: u32,
    _event: u32,
    _stage: lampas_model::direct3d11::ShaderStage,
    _validate: bool,
) -> Result<D3D11ShaderInstrumentationReport, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 11 shader instrumentation is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn shader_trace(
    _capture: &crate::file::Capture,
    _frame: u32,
    _event: u32,
    _stage: lampas_shader::trace::TraceStage,
    _invocation: lampas_shader::trace::Invocation,
    _export: Option<&str>,
    _validate: bool,
    _capacity: u32,
) -> Result<lampas_shader::trace::Trace, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 shader trace is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn shader_trace_scope(
    _capture: &crate::file::Capture,
    _frame: u32,
    _event: u32,
    _stage: lampas_shader::trace::TraceStage,
    _scope: lampas_shader::trace::TraceScope,
    _export: Option<&str>,
    _validate: bool,
    _capacity: u32,
) -> Result<lampas_shader::trace::Trace, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 shader trace is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn dynamic_access(
    _capture: &crate::file::Capture,
    _frame: u32,
    _event: u32,
    _validate: bool,
    _capacity: u32,
) -> Result<lampas_shader::access_trace::DynamicAccess, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 dynamic shader access tracing is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn dynamic_access_frame(
    _capture: &crate::file::Capture,
    _frame: u32,
    _validate: bool,
    _capacity: u32,
) -> Result<
    std::collections::BTreeMap<u32, lampas_shader::access_trace::DynamicAccess>,
    crate::file::Error,
> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 dynamic shader access tracing is only available on Windows".to_owned(),
    ))
}

#[cfg(not(windows))]
pub fn messages(
    _capture: &crate::file::Capture,
    _frame: u32,
    _event: u32,
    _stage: Option<lampas_shader::trace::TraceStage>,
    _export: Option<&str>,
    _validate: bool,
    _capacity: u32,
) -> Result<ShaderMessages, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "Direct3D 12 shader messages are only available on Windows".to_owned(),
    ))
}

#[cfg(windows)]
pub fn shader_access(bytecode: &[u8]) -> Option<lampas_shader::access::AccessSet> {
    if lampas_shader::dxil::is_dxil_container(bytecode) {
        let ir = dxc::disassemble_ir(bytecode).ok()?;
        lampas_shader::access::dxil_ir(&ir)
    } else if lampas_shader::dxbc::is_container(bytecode) {
        lampas_shader::access::dxbc(bytecode)
    } else {
        None
    }
}

#[cfg(windows)]
pub fn dxil_heap_bindings(bytecode: &[u8]) -> Vec<lampas_shader::dxil::heap::HeapBindingInfo> {
    if !lampas_shader::dxil::is_dxil_container(bytecode) {
        return Vec::new();
    }
    dxc::disassemble_ir(bytecode)
        .map(|ir| lampas_shader::dxil::heap::bindings(&ir))
        .unwrap_or_default()
}

#[cfg(not(windows))]
pub fn dxil_heap_bindings(_bytecode: &[u8]) -> Vec<lampas_shader::dxil::heap::HeapBindingInfo> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn shader_access(bytecode: &[u8]) -> Option<lampas_shader::access::AccessSet> {
    if lampas_shader::dxbc::is_container(bytecode) {
        lampas_shader::access::dxbc(bytecode)
    } else {
        None
    }
}

#[cfg(not(windows))]
pub fn reflect_d3d12_shader(
    _bytecode: &[u8],
    _stage: lampas_shader::reflect::ShaderStage,
) -> Result<Option<lampas_shader::dxbc::reflect::Reflection>, String> {
    Err("Direct3D 12 DXIL reflection is only available on Windows".to_owned())
}
