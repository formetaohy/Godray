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

use super::super::{
    D3D11ShaderInstrumentationReport, InstrumentationReport, MeshCapture, PixelProbeEvent,
    PixelProbeOutcome, Profile, ReplayOptions, ReplayOutcome, ReplayReadbacks,
    ShaderInstrumentationReport, ShaderMessages,
};
use crate::d3d11::Capture as D3d11Capture;
use crate::file::{Capture, Error};

use super::Runtime;

pub(crate) struct Backend;

fn unavailable(message: &'static str) -> Error {
    Error::Windows(message.to_owned())
}

impl Runtime for Backend {
    fn spawn_captured(command: &mut Command, _library: &Path) -> Result<Child, Error> {
        command.spawn().map_err(Error::Io)
    }

    fn shader_instrumentation(
        _capture: &Capture,
        _frame: u32,
        _event: u32,
        _stage: TraceStage,
        _export: Option<&str>,
        _validate: bool,
    ) -> Result<ShaderInstrumentationReport, Error> {
        Err(unavailable(
            "Direct3D 12 shader instrumentation is only available on Windows",
        ))
    }

    fn instrumentation(
        _capture: &Capture,
        _frame: u32,
        _validate: bool,
    ) -> Result<InstrumentationReport, Error> {
        Err(unavailable(
            "Direct3D 12 replay is only available on Windows",
        ))
    }

    fn overdraw(
        _capture: &Capture,
        _frame: u32,
        _event: u32,
        _width: u32,
        _height: u32,
        _validate: bool,
    ) -> Result<godray_model::OverdrawSamples, Error> {
        Err(unavailable(
            "Direct3D 12 overdraw is only available on Windows",
        ))
    }

    fn overdraw_batch(
        _capture: &Capture,
        _frame: u32,
        requests: &[super::super::OverdrawRequest],
        _validate: bool,
    ) -> Vec<Result<godray_model::OverdrawSamples, String>> {
        requests
            .iter()
            .map(|_| Err("Direct3D 12 overdraw is only available on Windows".to_owned()))
            .collect()
    }

    fn overdraw_d3d11_batch(
        _capture: &D3d11Capture,
        _frame: u32,
        requests: &[super::super::OverdrawRequest],
        _validate: bool,
    ) -> Vec<Result<godray_model::OverdrawSamples, String>> {
        requests
            .iter()
            .map(|_| Err("Direct3D 11 overdraw is only available on Windows".to_owned()))
            .collect()
    }

    fn overdraw_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _event: u32,
        _width: u32,
        _height: u32,
        _validate: bool,
    ) -> Result<godray_model::OverdrawSamples, Error> {
        Err(unavailable(
            "Direct3D 11 overdraw is only available on Windows",
        ))
    }

    fn profile(
        _capture: &Capture,
        _frame: u32,
        _validate: bool,
        _counters: bool,
    ) -> Result<Profile, Error> {
        Err(unavailable(
            "Direct3D 12 replay is only available on Windows",
        ))
    }

    fn disassemble_dxil(_code: &[u8]) -> Result<String, String> {
        Err("Direct3D 12 shader disassembly is only available on Windows".to_owned())
    }

    fn replay(
        _capture: &Capture,
        _frame: u32,
        _options: &ReplayOptions,
    ) -> Result<ReplayOutcome, Error> {
        Err(unavailable(
            "Direct3D 12 replay is only available on Windows",
        ))
    }

    fn replay_history_probes(
        _capture: &Capture,
        _frame: u32,
        _probes: &[(u32, Vec<ObjectId>)],
    ) -> Result<Option<ReplayReadbacks>, Error> {
        Err(unavailable(
            "Direct3D 12 replay is only available on Windows",
        ))
    }

    fn profile_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _validate: bool,
        _counters: bool,
    ) -> Result<Profile, Error> {
        Err(unavailable(
            "Direct3D 11 replay is only available on Windows",
        ))
    }

    fn read_stream_output_vertices_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _event: u32,
        _validate: bool,
    ) -> Result<BTreeMap<ObjectId, u64>, Error> {
        Err(unavailable(
            "Direct3D 11 replay is only available on Windows",
        ))
    }

    fn stream_output_vertices_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _validate: bool,
        _commands: &[godray_model::direct3d11::Command],
    ) -> Result<BTreeMap<ObjectId, u64>, Error> {
        Err(unavailable(
            "Direct3D 11 replay is only available on Windows",
        ))
    }

    fn capture_mesh_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _event: u32,
        _validate: bool,
        _stage: Option<godray_shader::reflect::ShaderStage>,
    ) -> Result<MeshCapture, Error> {
        Err(unavailable(
            "Direct3D 11 post-transform mesh export is only available on Windows",
        ))
    }

    fn capture_meshes_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _event: u32,
        _validate: bool,
        _stage: Option<godray_shader::reflect::ShaderStage>,
    ) -> Result<Vec<MeshCapture>, Error> {
        Err(unavailable(
            "Direct3D 11 post-transform mesh export is only available on Windows",
        ))
    }

    fn replay_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _options: &ReplayOptions,
    ) -> Result<ReplayOutcome, Error> {
        Err(unavailable(
            "Direct3D 11 replay is only available on Windows",
        ))
    }

    fn history_probe_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _requests: &[PixelProbeEvent],
        _validate: bool,
    ) -> Result<PixelProbeOutcome, Error> {
        Err(unavailable(
            "Direct3D 11 replay is only available on Windows",
        ))
    }

    fn shader_trace_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _event: u32,
        _stage: D3d11ShaderStage,
        _invocation: Invocation,
        _validate: bool,
        _capacity: u32,
    ) -> Result<Trace, Error> {
        Err(unavailable(
            "Direct3D 11 shader trace is only available on Windows",
        ))
    }

    fn shader_trace_scope_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _event: u32,
        _stage: D3d11ShaderStage,
        _scope: TraceScope,
        _validate: bool,
        _capacity: u32,
    ) -> Result<Trace, Error> {
        Err(unavailable(
            "Direct3D 11 shader trace is only available on Windows",
        ))
    }

    fn dynamic_access_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _event: u32,
        _validate: bool,
    ) -> Result<DynamicAccess, Error> {
        Err(unavailable(
            "Direct3D 11 dynamic shader access tracing is only available on Windows",
        ))
    }

    fn dynamic_access_frame_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _validate: bool,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
        Err(unavailable(
            "Direct3D 11 dynamic shader access tracing is only available on Windows",
        ))
    }

    fn dynamic_access_frame_events_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _events: &[u32],
        _validate: bool,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
        Err(unavailable(
            "Direct3D 11 dynamic shader access tracing is only available on Windows",
        ))
    }

    fn messages_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _event: u32,
        _stage: Option<D3d11ShaderStage>,
        _validate: bool,
        _capacity: u32,
    ) -> Result<ShaderMessages, Error> {
        Err(unavailable(
            "Direct3D 11 shader messages are only available on Windows",
        ))
    }

    fn instrumentation_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _validate: bool,
    ) -> Result<InstrumentationReport, Error> {
        Err(unavailable(
            "Direct3D 11 instrumentation is only available on Windows",
        ))
    }

    fn shader_instrumentation_d3d11(
        _capture: &D3d11Capture,
        _frame: u32,
        _event: u32,
        _stage: D3d11ShaderStage,
        _validate: bool,
    ) -> Result<D3D11ShaderInstrumentationReport, Error> {
        Err(unavailable(
            "Direct3D 11 shader instrumentation is only available on Windows",
        ))
    }

    fn shader_trace(
        _capture: &Capture,
        _frame: u32,
        _event: u32,
        _stage: TraceStage,
        _invocation: Invocation,
        _export: Option<&str>,
        _validate: bool,
        _capacity: u32,
    ) -> Result<Trace, Error> {
        Err(unavailable(
            "Direct3D 12 shader trace is only available on Windows",
        ))
    }

    fn shader_trace_scope(
        _capture: &Capture,
        _frame: u32,
        _event: u32,
        _stage: TraceStage,
        _scope: TraceScope,
        _export: Option<&str>,
        _validate: bool,
        _capacity: u32,
    ) -> Result<Trace, Error> {
        Err(unavailable(
            "Direct3D 12 shader trace is only available on Windows",
        ))
    }

    fn dynamic_access(
        _capture: &Capture,
        _frame: u32,
        _event: u32,
        _validate: bool,
        _capacity: u32,
    ) -> Result<DynamicAccess, Error> {
        Err(unavailable(
            "Direct3D 12 dynamic shader access tracing is only available on Windows",
        ))
    }

    fn dynamic_access_frame(
        _capture: &Capture,
        _frame: u32,
        _validate: bool,
        _capacity: u32,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
        Err(unavailable(
            "Direct3D 12 dynamic shader access tracing is only available on Windows",
        ))
    }

    fn dynamic_access_frame_events(
        _capture: &Capture,
        _frame: u32,
        _events: &[u32],
        _validate: bool,
        _capacity: u32,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
        Err(unavailable(
            "Direct3D 12 dynamic shader access tracing is only available on Windows",
        ))
    }

    fn messages(
        _capture: &Capture,
        _frame: u32,
        _event: u32,
        _stage: Option<TraceStage>,
        _export: Option<&str>,
        _validate: bool,
        _capacity: u32,
    ) -> Result<ShaderMessages, Error> {
        Err(unavailable(
            "Direct3D 12 shader messages are only available on Windows",
        ))
    }

    fn shader_access(bytecode: &[u8]) -> Option<AccessSet> {
        if godray_shader::dxbc::is_container(bytecode) {
            godray_shader::access::dxbc(bytecode)
        } else {
            None
        }
    }

    fn dxil_heap_bindings(_bytecode: &[u8]) -> Vec<HeapBindingInfo> {
        Vec::new()
    }

    fn reflect_d3d12_shader(
        _bytecode: &[u8],
        _stage: ReflectionStage,
    ) -> Result<Option<godray_shader::dxbc::reflect::Reflection>, String> {
        Err("Direct3D 12 DXIL reflection is only available on Windows".to_owned())
    }
}
