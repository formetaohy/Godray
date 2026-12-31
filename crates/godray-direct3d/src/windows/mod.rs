#[cfg(windows)]
mod agility;
mod api;
mod backend;
#[cfg(windows)]
mod barrier;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod com;
#[cfg(windows)]
mod d3d11;
#[cfg(windows)]
mod dxc;
#[cfg(windows)]
mod export;
#[cfg(windows)]
mod inject;
#[cfg(windows)]
mod mesh;
#[cfg(windows)]
mod multisample;
#[cfg(windows)]
mod native_buffers;
#[cfg(windows)]
mod opengl;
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

pub use api::*;
use backend::Runtime as _;

#[cfg(windows)]
pub use capture::godray_direct3d_attach;
#[cfg(windows)]
pub use mesh::{
    GenericProgramExport, MeshDrawPlan, MeshExtraction, MeshPlan, MeshShaderExtraction,
    MeshShaderPlan, MeshTarget, MirrorStage, TessellationPlan,
};
#[cfg(windows)]
pub use replay::{mesh_capture, mesh_shader_capture};

pub fn spawn_captured(
    command: &mut std::process::Command,
    library: &std::path::Path,
) -> Result<std::process::Child, crate::file::Error> {
    backend::Backend::spawn_captured(command, library)
}

pub fn shader_instrumentation(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
    stage: godray_shader::trace::TraceStage,
    export: Option<&str>,
    validate: bool,
) -> Result<ShaderInstrumentationReport, crate::file::Error> {
    backend::Backend::shader_instrumentation(capture, frame, event, stage, export, validate)
}

pub fn instrumentation(
    capture: &crate::file::Capture,
    frame: u32,
    validate: bool,
) -> Result<InstrumentationReport, crate::file::Error> {
    backend::Backend::instrumentation(capture, frame, validate)
}

pub fn overdraw(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<godray_model::OverdrawSamples, crate::file::Error> {
    backend::Backend::overdraw(capture, frame, event, width, height, validate)
}

pub use godray_model::OverdrawRequest;

pub fn overdraw_batch(
    capture: &crate::file::Capture,
    frame: u32,
    requests: &[OverdrawRequest],
    validate: bool,
) -> Vec<Result<godray_model::OverdrawSamples, String>> {
    backend::Backend::overdraw_batch(capture, frame, requests, validate)
}

pub fn overdraw_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<godray_model::OverdrawSamples, crate::file::Error> {
    backend::Backend::overdraw_d3d11(capture, frame, event, width, height, validate)
}

pub fn overdraw_d3d11_batch(
    capture: &crate::d3d11::Capture,
    frame: u32,
    requests: &[OverdrawRequest],
    validate: bool,
) -> Vec<Result<godray_model::OverdrawSamples, String>> {
    backend::Backend::overdraw_d3d11_batch(capture, frame, requests, validate)
}

pub fn profile(
    capture: &crate::file::Capture,
    frame: u32,
    validate: bool,
    counters: bool,
) -> Result<Profile, crate::file::Error> {
    backend::Backend::profile(capture, frame, validate, counters)
}

pub fn disassemble_dxil(code: &[u8]) -> Result<String, String> {
    backend::Backend::disassemble_dxil(code)
}

pub fn replay(
    capture: &crate::file::Capture,
    frame: u32,
    options: &ReplayOptions,
) -> Result<ReplayOutcome, crate::file::Error> {
    backend::Backend::replay(capture, frame, options)
}

pub fn replay_history_probes(
    capture: &crate::file::Capture,
    frame: u32,
    probes: &[(u32, Vec<godray_core::ObjectId>)],
) -> Result<Option<ReplayReadbacks>, crate::file::Error> {
    backend::Backend::replay_history_probes(capture, frame, probes)
}

pub fn profile_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    validate: bool,
    counters: bool,
) -> Result<Profile, crate::file::Error> {
    backend::Backend::profile_d3d11(capture, frame, validate, counters)
}

pub fn read_stream_output_vertices_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    validate: bool,
) -> Result<std::collections::BTreeMap<godray_core::ObjectId, u64>, crate::file::Error> {
    backend::Backend::read_stream_output_vertices_d3d11(capture, frame, event, validate)
}

pub fn stream_output_vertices_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    validate: bool,
    commands: &[godray_model::direct3d11::Command],
) -> Result<std::collections::BTreeMap<godray_core::ObjectId, u64>, crate::file::Error> {
    backend::Backend::stream_output_vertices_d3d11(capture, frame, validate, commands)
}

pub fn capture_mesh_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    validate: bool,
    stage: Option<godray_shader::reflect::ShaderStage>,
) -> Result<MeshCapture, crate::file::Error> {
    backend::Backend::capture_mesh_d3d11(capture, frame, event, validate, stage)
}

pub fn capture_meshes_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    validate: bool,
    stage: Option<godray_shader::reflect::ShaderStage>,
) -> Result<Vec<MeshCapture>, crate::file::Error> {
    backend::Backend::capture_meshes_d3d11(capture, frame, event, validate, stage)
}

#[cfg(windows)]
pub fn replay_opengl(
    capture: &crate::opengl::Capture,
    frame: u32,
    options: &ReplayOptions,
) -> Result<ReplayOutcome, crate::file::Error> {
    crate::windows::opengl::replay::replay(capture, frame, options)
}

#[cfg(not(windows))]
pub fn replay_opengl(
    _capture: &crate::opengl::Capture,
    _frame: u32,
    _options: &ReplayOptions,
) -> Result<ReplayOutcome, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "OpenGL replay is only available on Windows".to_owned(),
    ))
}

#[cfg(windows)]
pub fn profile_opengl(
    capture: &crate::opengl::Capture,
    frame: u32,
    validate: bool,
    counters: bool,
) -> Result<Profile, crate::file::Error> {
    crate::windows::opengl::replay::profile(capture, frame, validate, counters)
}

#[cfg(not(windows))]
pub fn profile_opengl(
    _capture: &crate::opengl::Capture,
    _frame: u32,
    _validate: bool,
    _counters: bool,
) -> Result<Profile, crate::file::Error> {
    Err(crate::file::Error::Windows(
        "OpenGL replay is only available on Windows".to_owned(),
    ))
}

pub fn replay_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    options: &ReplayOptions,
) -> Result<ReplayOutcome, crate::file::Error> {
    backend::Backend::replay_d3d11(capture, frame, options)
}

pub fn history_probe_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    requests: &[PixelProbeEvent],
    validate: bool,
) -> Result<PixelProbeOutcome, crate::file::Error> {
    backend::Backend::history_probe_d3d11(capture, frame, requests, validate)
}

pub fn shader_trace_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: godray_model::direct3d11::ShaderStage,
    invocation: godray_shader::trace::Invocation,
    validate: bool,
    capacity: u32,
) -> Result<godray_shader::trace::Trace, crate::file::Error> {
    backend::Backend::shader_trace_d3d11(
        capture, frame, event, stage, invocation, validate, capacity,
    )
}

pub fn shader_trace_scope_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: godray_model::direct3d11::ShaderStage,
    scope: godray_shader::trace::TraceScope,
    validate: bool,
    capacity: u32,
) -> Result<godray_shader::trace::Trace, crate::file::Error> {
    backend::Backend::shader_trace_scope_d3d11(
        capture, frame, event, stage, scope, validate, capacity,
    )
}

pub fn dynamic_access_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    validate: bool,
) -> Result<godray_shader::access_trace::DynamicAccess, crate::file::Error> {
    backend::Backend::dynamic_access_d3d11(capture, frame, event, validate)
}

pub fn dynamic_access_frame_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    validate: bool,
) -> Result<
    std::collections::BTreeMap<u32, godray_shader::access_trace::DynamicAccess>,
    crate::file::Error,
> {
    backend::Backend::dynamic_access_frame_d3d11(capture, frame, validate)
}

pub fn dynamic_access_frame_events_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    events: &[u32],
    validate: bool,
) -> Result<
    std::collections::BTreeMap<u32, godray_shader::access_trace::DynamicAccess>,
    crate::file::Error,
> {
    backend::Backend::dynamic_access_frame_events_d3d11(capture, frame, events, validate)
}

pub fn messages_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: Option<godray_model::direct3d11::ShaderStage>,
    validate: bool,
    capacity: u32,
) -> Result<ShaderMessages, crate::file::Error> {
    backend::Backend::messages_d3d11(capture, frame, event, stage, validate, capacity)
}

pub fn instrumentation_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    validate: bool,
) -> Result<InstrumentationReport, crate::file::Error> {
    backend::Backend::instrumentation_d3d11(capture, frame, validate)
}

pub fn shader_instrumentation_d3d11(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: godray_model::direct3d11::ShaderStage,
    validate: bool,
) -> Result<D3D11ShaderInstrumentationReport, crate::file::Error> {
    backend::Backend::shader_instrumentation_d3d11(capture, frame, event, stage, validate)
}

pub fn shader_trace(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
    stage: godray_shader::trace::TraceStage,
    invocation: godray_shader::trace::Invocation,
    export: Option<&str>,
    validate: bool,
    capacity: u32,
) -> Result<godray_shader::trace::Trace, crate::file::Error> {
    backend::Backend::shader_trace(
        capture, frame, event, stage, invocation, export, validate, capacity,
    )
}

pub fn shader_trace_scope(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
    stage: godray_shader::trace::TraceStage,
    scope: godray_shader::trace::TraceScope,
    export: Option<&str>,
    validate: bool,
    capacity: u32,
) -> Result<godray_shader::trace::Trace, crate::file::Error> {
    backend::Backend::shader_trace_scope(
        capture, frame, event, stage, scope, export, validate, capacity,
    )
}

pub fn dynamic_access(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
    validate: bool,
    capacity: u32,
) -> Result<godray_shader::access_trace::DynamicAccess, crate::file::Error> {
    backend::Backend::dynamic_access(capture, frame, event, validate, capacity)
}

pub fn dynamic_access_frame(
    capture: &crate::file::Capture,
    frame: u32,
    validate: bool,
    capacity: u32,
) -> Result<
    std::collections::BTreeMap<u32, godray_shader::access_trace::DynamicAccess>,
    crate::file::Error,
> {
    backend::Backend::dynamic_access_frame(capture, frame, validate, capacity)
}

pub fn dynamic_access_frame_events(
    capture: &crate::file::Capture,
    frame: u32,
    events: &[u32],
    validate: bool,
    capacity: u32,
) -> Result<
    std::collections::BTreeMap<u32, godray_shader::access_trace::DynamicAccess>,
    crate::file::Error,
> {
    backend::Backend::dynamic_access_frame_events(capture, frame, events, validate, capacity)
}

pub fn messages(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
    stage: Option<godray_shader::trace::TraceStage>,
    export: Option<&str>,
    validate: bool,
    capacity: u32,
) -> Result<ShaderMessages, crate::file::Error> {
    backend::Backend::messages(capture, frame, event, stage, export, validate, capacity)
}

pub fn shader_access(bytecode: &[u8]) -> Option<godray_shader::access::AccessSet> {
    backend::Backend::shader_access(bytecode)
}

pub fn dxil_heap_bindings(bytecode: &[u8]) -> Vec<godray_shader::dxil::heap::HeapBindingInfo> {
    backend::Backend::dxil_heap_bindings(bytecode)
}

pub fn reflect_d3d12_shader(
    bytecode: &[u8],
    stage: godray_shader::reflect::ShaderStage,
) -> Result<Option<godray_shader::dxbc::reflect::Reflection>, String> {
    backend::Backend::reflect_d3d12_shader(bytecode, stage)
}
