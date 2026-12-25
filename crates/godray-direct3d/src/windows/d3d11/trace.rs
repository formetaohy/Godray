use godray_core::ObjectId;
use godray_model::direct3d11 as md;
use godray_shader::dxbc::trace as dxbc_trace;
use godray_shader::trace::{Invocation, Trace, TraceScope, decode_records};

use crate::file::Error;

use super::query::flush_context;
use super::replay::{Scene, SceneProbe, windows_error};
use super::shader::{
    create_instrumented_shader, create_probe_buffer, read_probe_buffer, resolve_stage_shader,
    trace_stage,
};

pub fn shader_trace(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: md::ShaderStage,
    invocation: Invocation,
    validate: bool,
    capacity: u32,
) -> Result<Trace, Error> {
    shader_trace_scope(
        capture,
        frame,
        event,
        stage,
        TraceScope::Invocation(invocation),
        validate,
        capacity,
    )
}

pub fn shader_trace_scope(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: md::ShaderStage,
    scope: TraceScope,
    validate: bool,
    capacity: u32,
) -> Result<Trace, Error> {
    let expected = trace_stage(stage);
    if scope.stage() != expected {
        return Err(windows_error(
            "Direct3D 11 shader trace stage does not match its invocation",
        ));
    }
    let (shader_id, shader) =
        resolve_stage_shader(capture, frame, event, stage, "Direct3D 11 shader trace")?;
    let lines = crate::debug::shader_lines(&capture.path, &capture.debug_files, &shader.bytecode);
    let instrumented =
        dxbc_trace::instrument_scope_with_lines(&shader.bytecode, scope, capacity, lines.as_ref())
            .map_err(|error| {
                windows_error(format!("Direct3D 11 shader trace instrumentation: {error}"))
            })?;
    let frame_entry = capture.check_replayable(frame)?;
    let total_bytes = u32::try_from(instrumented.buffer_bytes)
        .map_err(|_| windows_error("Direct3D 11 trace buffer size exceeds 4 GiB"))?;
    let mut scene = Scene::new_instrumented(capture, validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    let linkage = match shader.class_linkage {
        Some(id) => Some(scene.class_linkage(id)?),
        None => None,
    };
    let alternate = create_instrumented_shader(
        &scene.device,
        shader,
        &instrumented.bytecode,
        linkage.as_ref(),
    )?;
    let mut initial = vec![0xffu8; total_bytes as usize];
    if let Some(offset) = instrumented.counter_offset {
        let start = usize::try_from(offset)
            .map_err(|_| windows_error("Direct3D 11 trace counter offset exceeds this host"))?;
        let counter = initial.get_mut(start..start + 4).ok_or_else(|| {
            windows_error("Direct3D 11 trace counter lies outside the trace buffer")
        })?;
        counter.fill(0);
    }
    let buffer = create_probe_buffer(&scene.device, &initial)?;
    scene.probe = Some(SceneProbe {
        stage,
        shader: shader_id,
        alternate: alternate.raw(),
        uav: buffer.uav.clone(),
        slot: instrumented.uav_slot,
        event: event as usize,
    });
    let context = scene.context.clone();
    scene.execute_commands(
        capture,
        &context,
        &frame_entry.commands,
        None,
        Some(event as usize),
        None,
    )?;
    flush_context(&context);
    let bytes = read_probe_buffer(&context, &buffer)?;
    drop(alternate);
    if let Some(report) = scene.validation()
        && report.errors > 0
    {
        return Err(windows_error(format!(
            "Direct3D 11 shader trace raised {} validation error(s): {}",
            report.errors,
            report.messages.join("\n")
        )));
    }
    let (records, truncated) = decode_records(&instrumented.points, &bytes, capacity)
        .map_err(|error| windows_error(format!("Direct3D 11 shader trace decoding: {error}")))?;
    Ok(Trace {
        pipeline: ObjectId::NONE,
        shader: shader_id,
        shader_object: false,
        stage: expected,
        group: None,
        scope,
        points: instrumented.points,
        records,
        capacity,
        truncated,
    })
}
