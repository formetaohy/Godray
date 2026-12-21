use std::collections::BTreeMap;

use lampas_model::OverdrawCoverage;
use lampas_model::direct3d11 as md;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_QUERY_DATA_PIPELINE_STATISTICS, D3D11_QUERY_PIPELINE_STATISTICS, ID3D11Device,
};

use crate::file::Error;
use crate::windows::{
    D3D11ShaderInstrumentationReport, InstrumentationEvent, InstrumentationReport,
};

use super::query::{create_query, flush_context, wait_query};
use super::replay::{Scene, SceneProbe, SceneStatistics, windows_error};
use super::shader::{
    create_instrumented_shader, create_probe_buffer, read_probe_buffer, resolve_stage_shader,
    trace_stage,
};

fn instrumentation_kind(command: &md::Command) -> Option<&'static str> {
    match command {
        md::Command::Draw { .. } => Some("draw"),
        md::Command::DrawIndexed { .. } => Some("draw-indexed"),
        md::Command::DrawInstanced { .. } => Some("draw-instanced"),
        md::Command::DrawIndexedInstanced { .. } => Some("draw-indexed-instanced"),
        md::Command::DrawAuto => Some("draw-auto"),
        md::Command::DrawInstancedIndirect { .. } => Some("draw-instanced-indirect"),
        md::Command::DrawIndexedInstancedIndirect { .. } => Some("draw-indexed-instanced-indirect"),
        md::Command::Dispatch { .. } => Some("dispatch"),
        md::Command::DispatchIndirect { .. } => Some("dispatch-indirect"),
        _ => None,
    }
}

fn create_scene_statistics(
    device: &ID3D11Device,
    commands: &[md::Command],
) -> Result<Option<SceneStatistics>, Error> {
    let mut events = Vec::new();
    let mut queries = BTreeMap::new();
    for (index, command) in commands.iter().enumerate() {
        let Some(kind) = instrumentation_kind(command) else {
            continue;
        };
        let event = u32::try_from(index + 1)
            .map_err(|_| windows_error("Direct3D 11 instrumentation event count exceeds u32"))?;
        let query = create_query(
            device,
            D3D11_QUERY_PIPELINE_STATISTICS,
            "instrumentation pipeline statistics",
        )?;
        queries.insert(event, query);
        events.push((event, kind));
    }
    if events.is_empty() {
        return Ok(None);
    }
    Ok(Some(SceneStatistics { events, queries }))
}

pub fn instrumentation(
    capture: &crate::d3d11::Capture,
    frame: u32,
    validate: bool,
) -> Result<InstrumentationReport, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let mut scene = Scene::new(capture, validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    scene.statistics = create_scene_statistics(&scene.device, &frame_entry.commands)?;
    let context = scene.context.clone();
    scene.execute_commands(capture, &context, &frame_entry.commands, None, None, None)?;
    flush_context(&context);
    let statistics = scene.statistics.take();
    let mut events = Vec::new();
    if let Some(statistics) = statistics {
        for (event, kind) in statistics.events {
            let query = statistics.queries.get(&event).ok_or_else(|| {
                windows_error("Direct3D 11 instrumentation state is missing a query")
            })?;
            let data: D3D11_QUERY_DATA_PIPELINE_STATISTICS =
                wait_query(&context, query, "instrumentation pipeline statistics")?;
            events.push(InstrumentationEvent {
                event,
                kind,
                metrics: [
                    data.IAVertices,
                    data.IAPrimitives,
                    data.VSInvocations,
                    data.GSInvocations,
                    data.GSPrimitives,
                    data.CInvocations,
                    data.CPrimitives,
                    data.PSInvocations,
                    data.HSInvocations,
                    data.DSInvocations,
                    data.CSInvocations,
                ],
            });
        }
    }
    let validation = scene.validation();
    Ok(InstrumentationReport {
        frame,
        events,
        validation,
    })
}

pub fn overdraw(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<OverdrawCoverage, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let (shader_id, shader) = resolve_stage_shader(
        capture,
        frame,
        event,
        md::ShaderStage::Pixel,
        "Direct3D 11 overdraw",
    )?;
    let instrumented =
        lampas_shader::dxbc::overdraw::instrument(&shader.bytecode, width, height, 0).map_err(
            |error| windows_error(format!("Direct3D 11 overdraw instrumentation: {error}")),
        )?;
    let buffer_bytes = usize::try_from(instrumented.buffer_bytes)
        .map_err(|_| windows_error("Direct3D 11 overdraw buffer size exceeds this host"))?;
    let mut scene = Scene::new(capture, validate)?;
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
    let initial = vec![0u8; buffer_bytes];
    let buffer = create_probe_buffer(&scene.device, &initial)?;
    scene.probe = Some(SceneProbe {
        stage: md::ShaderStage::Pixel,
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
            "Direct3D 11 overdraw raised {} validation error(s): {}",
            report.errors,
            report.messages.join("\n")
        )));
    }
    let counts = lampas_shader::overdraw::decode(width, height, &bytes)
        .map_err(|error| windows_error(format!("Direct3D 11 overdraw decoding: {error}")))?;
    Ok(OverdrawCoverage::new(width, height, counts))
}

pub fn shader_instrumentation(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: md::ShaderStage,
    validate: bool,
) -> Result<D3D11ShaderInstrumentationReport, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let (shader_id, shader) = resolve_stage_shader(
        capture,
        frame,
        event,
        stage,
        "Direct3D 11 shader instrumentation",
    )?;
    let expected = trace_stage(stage);
    let lines = crate::debug::shader_lines(&capture.path, &capture.debug_files, &shader.bytecode);
    let instrumented = lampas_shader::dxbc::counts::instrument_reserved_with_lines(
        &shader.bytecode,
        0,
        lines.as_ref(),
    )
    .map_err(|error| windows_error(format!("Direct3D 11 shader instrumentation: {error}")))?;
    let buffer_bytes = usize::try_from(instrumented.plan.buffer_bytes())
        .map_err(|_| windows_error("Direct3D 11 instrumentation buffer size exceeds this host"))?;
    let mut scene = Scene::new(capture, validate)?;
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
    let initial = vec![0u8; buffer_bytes];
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
            "Direct3D 11 shader instrumentation raised {} validation error(s): {}",
            report.errors,
            report.messages.join("\n")
        )));
    }
    let counters = lampas_shader::counts::decode(&instrumented.plan, &bytes).map_err(|error| {
        windows_error(format!(
            "Direct3D 11 shader instrumentation decoding: {error}"
        ))
    })?;
    Ok(D3D11ShaderInstrumentationReport {
        shader: shader_id,
        stage: expected,
        layout: instrumented.plan,
        counters,
    })
}
