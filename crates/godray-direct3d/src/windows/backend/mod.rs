use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Child, Command};

use godray_core::ObjectId;
use godray_model::direct3d11::ShaderStage as D3d11ShaderStage;
use godray_shader::access::AccessSet;
use godray_shader::access_trace::DynamicAccess;
use godray_shader::dxil::heap::HeapBindingInfo;
use godray_shader::reflect::ShaderStage as ReflectionStage;
use godray_shader::trace::{Invocation, Trace, TraceScope, TraceStage};

use crate::d3d11::Capture as D3d11Capture;
use crate::file::{Capture, Error};

use super::{
    D3D11ShaderInstrumentationReport, InstrumentationReport, MeshCapture, PixelProbeEvent,
    PixelProbeOutcome, Profile, ReplayOptions, ReplayOutcome, ReplayReadbacks,
    ShaderInstrumentationReport, ShaderMessages,
};

pub trait Runtime {
    fn spawn_captured(command: &mut Command, library: &Path) -> Result<Child, Error>;

    fn shader_instrumentation(
        capture: &Capture,
        frame: u32,
        event: u32,
        stage: TraceStage,
        export: Option<&str>,
        validate: bool,
    ) -> Result<ShaderInstrumentationReport, Error>;

    fn instrumentation(
        capture: &Capture,
        frame: u32,
        validate: bool,
    ) -> Result<InstrumentationReport, Error>;

    fn overdraw(
        capture: &Capture,
        frame: u32,
        event: u32,
        width: u32,
        height: u32,
        validate: bool,
    ) -> Result<godray_model::OverdrawSamples, Error>;

    fn overdraw_batch(
        capture: &Capture,
        frame: u32,
        requests: &[super::OverdrawRequest],
        validate: bool,
    ) -> Vec<Result<godray_model::OverdrawSamples, String>>;

    fn overdraw_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        width: u32,
        height: u32,
        validate: bool,
    ) -> Result<godray_model::OverdrawSamples, Error>;

    fn overdraw_d3d11_batch(
        capture: &D3d11Capture,
        frame: u32,
        requests: &[super::OverdrawRequest],
        validate: bool,
    ) -> Vec<Result<godray_model::OverdrawSamples, String>>;

    fn profile(
        capture: &Capture,
        frame: u32,
        validate: bool,
        counters: bool,
    ) -> Result<Profile, Error>;

    fn disassemble_dxil(code: &[u8]) -> Result<String, String>;

    fn replay(
        capture: &Capture,
        frame: u32,
        options: &ReplayOptions,
    ) -> Result<ReplayOutcome, Error>;

    fn replay_history_probes(
        capture: &Capture,
        frame: u32,
        probes: &[(u32, Vec<ObjectId>)],
    ) -> Result<Option<ReplayReadbacks>, Error>;

    fn profile_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        validate: bool,
        counters: bool,
    ) -> Result<Profile, Error>;

    fn read_stream_output_vertices_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        validate: bool,
    ) -> Result<BTreeMap<ObjectId, u64>, Error>;

    fn stream_output_vertices_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        validate: bool,
        commands: &[godray_model::direct3d11::Command],
    ) -> Result<BTreeMap<ObjectId, u64>, Error>;

    fn capture_mesh_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        validate: bool,
        stage: Option<godray_shader::reflect::ShaderStage>,
    ) -> Result<MeshCapture, Error>;

    fn capture_meshes_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        validate: bool,
        stage: Option<godray_shader::reflect::ShaderStage>,
    ) -> Result<Vec<MeshCapture>, Error>;

    fn replay_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        options: &ReplayOptions,
    ) -> Result<ReplayOutcome, Error>;

    fn history_probe_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        requests: &[PixelProbeEvent],
        validate: bool,
    ) -> Result<PixelProbeOutcome, Error>;

    fn shader_trace_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        stage: D3d11ShaderStage,
        invocation: Invocation,
        validate: bool,
        capacity: u32,
    ) -> Result<Trace, Error>;

    fn shader_trace_scope_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        stage: D3d11ShaderStage,
        scope: TraceScope,
        validate: bool,
        capacity: u32,
    ) -> Result<Trace, Error>;

    fn dynamic_access_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        validate: bool,
    ) -> Result<DynamicAccess, Error>;

    fn dynamic_access_frame_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        validate: bool,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error>;

    fn dynamic_access_frame_events_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        events: &[u32],
        validate: bool,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error>;

    fn messages_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        stage: Option<D3d11ShaderStage>,
        validate: bool,
        capacity: u32,
    ) -> Result<ShaderMessages, Error>;

    fn instrumentation_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        validate: bool,
    ) -> Result<InstrumentationReport, Error>;

    fn shader_instrumentation_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        stage: D3d11ShaderStage,
        validate: bool,
    ) -> Result<D3D11ShaderInstrumentationReport, Error>;

    fn shader_trace(
        capture: &Capture,
        frame: u32,
        event: u32,
        stage: TraceStage,
        invocation: Invocation,
        export: Option<&str>,
        validate: bool,
        capacity: u32,
    ) -> Result<Trace, Error>;

    fn shader_trace_scope(
        capture: &Capture,
        frame: u32,
        event: u32,
        stage: TraceStage,
        scope: TraceScope,
        export: Option<&str>,
        validate: bool,
        capacity: u32,
    ) -> Result<Trace, Error>;

    fn dynamic_access(
        capture: &Capture,
        frame: u32,
        event: u32,
        validate: bool,
        capacity: u32,
    ) -> Result<DynamicAccess, Error>;

    fn dynamic_access_frame(
        capture: &Capture,
        frame: u32,
        validate: bool,
        capacity: u32,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error>;

    fn dynamic_access_frame_events(
        capture: &Capture,
        frame: u32,
        events: &[u32],
        validate: bool,
        capacity: u32,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error>;

    fn messages(
        capture: &Capture,
        frame: u32,
        event: u32,
        stage: Option<TraceStage>,
        export: Option<&str>,
        validate: bool,
        capacity: u32,
    ) -> Result<ShaderMessages, Error>;

    fn shader_access(bytecode: &[u8]) -> Option<AccessSet>;

    fn dxil_heap_bindings(bytecode: &[u8]) -> Vec<HeapBindingInfo>;

    fn reflect_d3d12_shader(
        bytecode: &[u8],
        stage: ReflectionStage,
    ) -> Result<Option<godray_shader::dxbc::reflect::Reflection>, String>;
}

#[cfg(windows)]
#[path = "native.rs"]
mod implementation;
#[cfg(not(windows))]
#[path = "unsupported.rs"]
mod implementation;

pub(crate) use implementation::Backend;
