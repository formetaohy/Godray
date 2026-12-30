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

impl Runtime for Backend {
    fn spawn_captured(command: &mut Command, library: &Path) -> Result<Child, Error> {
        crate::windows::inject::spawn_captured(command, library)
    }

    fn shader_instrumentation(
        capture: &Capture,
        frame: u32,
        event: u32,
        stage: TraceStage,
        export: Option<&str>,
        validate: bool,
    ) -> Result<ShaderInstrumentationReport, Error> {
        crate::windows::replay::shader_instrumentation(
            capture, frame, event, stage, export, validate,
        )
    }

    fn instrumentation(
        capture: &Capture,
        frame: u32,
        validate: bool,
    ) -> Result<InstrumentationReport, Error> {
        crate::windows::replay::instrumentation(capture, frame, validate)
    }

    fn overdraw(
        capture: &Capture,
        frame: u32,
        event: u32,
        width: u32,
        height: u32,
        validate: bool,
    ) -> Result<godray_model::OverdrawSamples, Error> {
        crate::windows::replay::shader_overdraw(capture, frame, event, width, height, validate)
    }

    fn overdraw_batch(
        capture: &Capture,
        frame: u32,
        requests: &[super::super::OverdrawRequest],
        validate: bool,
    ) -> Vec<Result<godray_model::OverdrawSamples, String>> {
        crate::windows::replay::shader_overdraw_batch(capture, frame, requests, validate)
    }

    fn overdraw_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        width: u32,
        height: u32,
        validate: bool,
    ) -> Result<godray_model::OverdrawSamples, Error> {
        crate::windows::d3d11::overdraw(capture, frame, event, width, height, validate)
    }

    fn overdraw_d3d11_batch(
        capture: &D3d11Capture,
        frame: u32,
        requests: &[super::super::OverdrawRequest],
        validate: bool,
    ) -> Vec<Result<godray_model::OverdrawSamples, String>> {
        crate::windows::d3d11::overdraw_batch(capture, frame, requests, validate)
    }

    fn profile(
        capture: &Capture,
        frame: u32,
        validate: bool,
        counters: bool,
    ) -> Result<Profile, Error> {
        crate::windows::replay::profile(capture, frame, validate, counters)
    }

    fn disassemble_dxil(code: &[u8]) -> Result<String, String> {
        crate::windows::shader::disassemble_dxil(code)
    }

    fn replay(
        capture: &Capture,
        frame: u32,
        options: &ReplayOptions,
    ) -> Result<ReplayOutcome, Error> {
        crate::windows::replay::replay(capture, frame, options)
    }

    fn replay_history_probes(
        capture: &Capture,
        frame: u32,
        probes: &[(u32, Vec<ObjectId>)],
    ) -> Result<Option<ReplayReadbacks>, Error> {
        crate::windows::replay::replay_history_probes(capture, frame, probes)
    }

    fn profile_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        validate: bool,
        counters: bool,
    ) -> Result<Profile, Error> {
        crate::windows::d3d11::profile(capture, frame, validate, counters)
    }

    fn read_stream_output_vertices_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        validate: bool,
    ) -> Result<BTreeMap<ObjectId, u64>, Error> {
        crate::windows::d3d11::read_stream_output_vertices(capture, frame, event, validate)
    }

    fn stream_output_vertices_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        validate: bool,
        commands: &[godray_model::direct3d11::Command],
    ) -> Result<BTreeMap<ObjectId, u64>, Error> {
        crate::windows::d3d11::stream_output_vertices(capture, frame, validate, commands)
    }

    fn capture_mesh_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        validate: bool,
        stage: Option<godray_shader::reflect::ShaderStage>,
    ) -> Result<MeshCapture, Error> {
        crate::windows::d3d11::capture_mesh(capture, frame, event, validate, stage)
    }

    fn capture_meshes_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        validate: bool,
        stage: Option<godray_shader::reflect::ShaderStage>,
    ) -> Result<Vec<MeshCapture>, Error> {
        crate::windows::d3d11::capture_meshes(capture, frame, event, validate, stage)
    }

    fn replay_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        options: &ReplayOptions,
    ) -> Result<ReplayOutcome, Error> {
        crate::windows::d3d11::replay(capture, frame, options)
    }

    fn history_probe_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        requests: &[PixelProbeEvent],
        validate: bool,
    ) -> Result<PixelProbeOutcome, Error> {
        crate::windows::d3d11::history_probe(capture, frame, requests, validate)
    }

    fn shader_trace_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        stage: D3d11ShaderStage,
        invocation: Invocation,
        validate: bool,
        capacity: u32,
    ) -> Result<Trace, Error> {
        crate::windows::d3d11::shader_trace(
            capture, frame, event, stage, invocation, validate, capacity,
        )
    }

    fn shader_trace_scope_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        stage: D3d11ShaderStage,
        scope: TraceScope,
        validate: bool,
        capacity: u32,
    ) -> Result<Trace, Error> {
        crate::windows::d3d11::shader_trace_scope(
            capture, frame, event, stage, scope, validate, capacity,
        )
    }

    fn dynamic_access_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        validate: bool,
    ) -> Result<DynamicAccess, Error> {
        crate::windows::d3d11::dynamic_access(capture, frame, event, validate)
    }

    fn dynamic_access_frame_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        validate: bool,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
        crate::windows::d3d11::dynamic_access_frame(capture, frame, validate)
    }

    fn dynamic_access_frame_events_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        events: &[u32],
        validate: bool,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
        crate::windows::d3d11::dynamic_access_frame_events(capture, frame, events, validate)
    }

    fn messages_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        stage: Option<D3d11ShaderStage>,
        validate: bool,
        capacity: u32,
    ) -> Result<ShaderMessages, Error> {
        crate::windows::d3d11::messages(capture, frame, event, stage, validate, capacity)
    }

    fn instrumentation_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        validate: bool,
    ) -> Result<InstrumentationReport, Error> {
        crate::windows::d3d11::instrumentation(capture, frame, validate)
    }

    fn shader_instrumentation_d3d11(
        capture: &D3d11Capture,
        frame: u32,
        event: u32,
        stage: D3d11ShaderStage,
        validate: bool,
    ) -> Result<D3D11ShaderInstrumentationReport, Error> {
        crate::windows::d3d11::shader_instrumentation(capture, frame, event, stage, validate)
    }

    fn shader_trace(
        capture: &Capture,
        frame: u32,
        event: u32,
        stage: TraceStage,
        invocation: Invocation,
        export: Option<&str>,
        validate: bool,
        capacity: u32,
    ) -> Result<Trace, Error> {
        crate::windows::replay::shader_trace(
            capture, frame, event, stage, invocation, export, validate, capacity,
        )
    }

    fn shader_trace_scope(
        capture: &Capture,
        frame: u32,
        event: u32,
        stage: TraceStage,
        scope: TraceScope,
        export: Option<&str>,
        validate: bool,
        capacity: u32,
    ) -> Result<Trace, Error> {
        crate::windows::replay::shader_trace_scope(
            capture, frame, event, stage, scope, export, validate, capacity,
        )
    }

    fn dynamic_access(
        capture: &Capture,
        frame: u32,
        event: u32,
        validate: bool,
        capacity: u32,
    ) -> Result<DynamicAccess, Error> {
        crate::windows::replay::dynamic_access(capture, frame, event, validate, capacity)
    }

    fn dynamic_access_frame(
        capture: &Capture,
        frame: u32,
        validate: bool,
        capacity: u32,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
        crate::windows::replay::dynamic_access_frame(capture, frame, validate, capacity)
    }

    fn dynamic_access_frame_events(
        capture: &Capture,
        frame: u32,
        events: &[u32],
        validate: bool,
        capacity: u32,
    ) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
        crate::windows::replay::dynamic_access_frame_events(
            capture,
            frame,
            Some(events),
            validate,
            capacity,
        )
    }

    fn messages(
        capture: &Capture,
        frame: u32,
        event: u32,
        stage: Option<TraceStage>,
        export: Option<&str>,
        validate: bool,
        capacity: u32,
    ) -> Result<ShaderMessages, Error> {
        crate::windows::replay::messages(capture, frame, event, stage, export, validate, capacity)
    }

    fn shader_access(bytecode: &[u8]) -> Option<AccessSet> {
        if godray_shader::dxil::is_dxil_container(bytecode) {
            let ir = crate::windows::dxc::disassemble_ir(bytecode).ok()?;
            godray_shader::access::dxil_ir(&ir)
        } else if godray_shader::dxbc::is_container(bytecode) {
            godray_shader::access::dxbc(bytecode)
        } else {
            None
        }
    }

    fn dxil_heap_bindings(bytecode: &[u8]) -> Vec<HeapBindingInfo> {
        if !godray_shader::dxil::is_dxil_container(bytecode) {
            return Vec::new();
        }
        crate::windows::dxc::disassemble_ir(bytecode)
            .map(|ir| godray_shader::dxil::heap::bindings(&ir))
            .unwrap_or_default()
    }

    fn reflect_d3d12_shader(
        bytecode: &[u8],
        stage: ReflectionStage,
    ) -> Result<Option<godray_shader::dxbc::reflect::Reflection>, String> {
        crate::windows::reflection::reflect_shader(bytecode, stage)
    }
}
