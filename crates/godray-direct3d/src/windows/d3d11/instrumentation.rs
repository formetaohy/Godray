use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_model::direct3d11 as md;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_QUERY_DATA_PIPELINE_STATISTICS, D3D11_QUERY_PIPELINE_STATISTICS, ID3D11Device,
};

use crate::file::Error;
use crate::windows::{
    D3D11ShaderInstrumentationReport, InstrumentationEvent, InstrumentationReport, OverdrawRequest,
};

use super::query::{create_query, flush_context, wait_query};
use super::replay::{
    Scene, SceneOverdrawBatch, SceneOverdrawBatchProbe, SceneProbe, SceneStatistics, windows_error,
};
use super::shader::{
    create_instrumented_pixel_shader, create_instrumented_shader, create_log_probe_buffer,
    create_probe_buffer, read_log_probe_buffer, read_probe_buffer, resolve_stage_shader,
    scan_bound_shader, trace_stage,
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
    let mut scene = Scene::new_instrumented(capture, validate)?;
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
) -> Result<godray_model::OverdrawSamples, Error> {
    let request = OverdrawRequest {
        event,
        width,
        height,
    };
    overdraw_batch(capture, frame, &[request], validate)
        .pop()
        .unwrap_or_else(|| Err("Direct3D 11 overdraw produced no result".to_owned()))
        .map_err(|message| windows_error(format!("Direct3D 11 overdraw: {message}")))
}

struct OverdrawCandidate {
    index: usize,
    event: u32,
    width: u32,
    height: u32,
    shader: Option<ObjectId>,
}

struct OverdrawBatchProbe {
    index: usize,
    event: u32,
    width: u32,
    height: u32,
    tag: u32,
    shader: Option<ObjectId>,
    bytecode: Vec<u8>,
    slot: u32,
}

pub fn overdraw_batch(
    capture: &crate::d3d11::Capture,
    frame: u32,
    requests: &[OverdrawRequest],
    validate: bool,
) -> Vec<Result<godray_model::OverdrawSamples, String>> {
    let mut results: Vec<Option<Result<godray_model::OverdrawSamples, String>>> =
        requests.iter().map(|_| None).collect();
    let frame_entry = match capture.check_replayable(frame) {
        Ok(frame_entry) => frame_entry,
        Err(error) => {
            let message = error.to_string();
            return requests.iter().map(|_| Err(message.clone())).collect();
        }
    };
    let commands = &frame_entry.commands;
    let mut ordered: Vec<usize> = (0..requests.len()).collect();
    ordered.sort_by_key(|index| requests[*index].event);
    let mut candidates: Vec<OverdrawCandidate> = Vec::new();
    let mut cursor = 0usize;
    let mut bound = None;
    let mut current_event = None;
    let mut scan_error: Option<String> = None;
    for request_index in ordered {
        let request = requests[request_index];
        if let Some(message) = &scan_error {
            results[request_index] = Some(Err(message.clone()));
            continue;
        }
        if request.event == 0 || request.event as usize > commands.len() {
            results[request_index] = Some(Err(format!(
                "Direct3D 11 frame {frame} has no event {}",
                request.event
            )));
            continue;
        }
        if current_event != Some(request.event) {
            let target = request.event as usize - 1;
            if let Err(error) = scan_bound_shader(
                capture,
                &commands[cursor..target],
                md::ShaderStage::Pixel,
                "Direct3D 11 overdraw",
                &mut bound,
            ) {
                let message = error.to_string();
                scan_error = Some(message.clone());
                results[request_index] = Some(Err(message));
                continue;
            }
            cursor = target;
            current_event = Some(request.event);
        }
        let command = &commands[request.event as usize - 1];
        if !super::replay::is_draw_command(command) {
            results[request_index] = Some(Err(format!(
                "Direct3D 11 overdraw requires a draw event, but event {} is not a draw",
                request.event
            )));
            continue;
        }
        if let Some(shader_id) = bound {
            let Some(shader) = capture.shaders.get(&shader_id) else {
                results[request_index] = Some(Err(format!(
                    "Direct3D 11 shader {} is missing",
                    shader_id.raw()
                )));
                continue;
            };
            if shader.stage != md::ShaderStage::Pixel {
                results[request_index] = Some(Err(format!(
                    "Direct3D 11 shader {} is a {} shader, not pixel",
                    shader_id.raw(),
                    shader.stage.name()
                )));
                continue;
            }
        }
        if let Err(error) = godray_shader::overdraw::buffer_bytes(request.width, request.height) {
            results[request_index] = Some(Err(format!("Direct3D 11 overdraw buffer: {error}")));
            continue;
        }
        let capacity = godray_shader::overdraw::log_capacity();
        let pixels = u64::from(request.width).saturating_mul(u64::from(request.height));
        if pixels > u64::from(capacity) {
            results[request_index] = Some(Err(format!(
                "Direct3D 11 overdraw render target {}x{} can cover {pixels} fragments, exceeding the overdraw log capacity {capacity}",
                request.width, request.height
            )));
            continue;
        }
        candidates.push(OverdrawCandidate {
            index: request_index,
            event: request.event,
            width: request.width,
            height: request.height,
            shader: bound,
        });
    }
    if candidates.is_empty() {
        return results
            .into_iter()
            .map(|result| {
                result.unwrap_or_else(|| Err("Direct3D 11 overdraw produced no result".to_owned()))
            })
            .collect();
    }
    let capacity = godray_shader::overdraw::log_capacity();
    let dimensions: Vec<(u32, u32)> = candidates
        .iter()
        .map(|candidate| (candidate.width, candidate.height))
        .collect();
    let mut batches: Vec<Vec<usize>> = godray_model::plan_overdraw_log_batches(&dimensions);
    while let Some(chunk) = batches.pop() {
        let mut probes = Vec::with_capacity(chunk.len());
        for (tag, &candidate_index) in chunk.iter().enumerate() {
            let candidate = &candidates[candidate_index];
            let tag = match u32::try_from(tag) {
                Ok(tag) => tag,
                Err(_) => {
                    results[candidate.index] = Some(Err(
                        "Direct3D 11 overdraw event tag exceeds 32 bits".to_owned(),
                    ));
                    continue;
                }
            };
            let instrumented = if let Some(shader_id) = candidate.shader {
                let Some(shader) = capture.shaders.get(&shader_id) else {
                    results[candidate.index] = Some(Err(format!(
                        "Direct3D 11 shader {} is missing",
                        shader_id.raw()
                    )));
                    continue;
                };
                godray_shader::dxbc::overdraw::instrument_log(
                    &shader.bytecode,
                    candidate.width,
                    candidate.height,
                    0,
                    capacity,
                    tag,
                )
            } else {
                godray_shader::dxbc::overdraw::instrument_log_empty(
                    candidate.width,
                    candidate.height,
                    0,
                    capacity,
                    tag,
                )
            };
            let instrumented = match instrumented {
                Ok(instrumented) => instrumented,
                Err(error) => {
                    results[candidate.index] = Some(Err(format!(
                        "Direct3D 11 overdraw instrumentation: {error}"
                    )));
                    continue;
                }
            };
            probes.push(OverdrawBatchProbe {
                index: candidate.index,
                event: candidate.event,
                width: candidate.width,
                height: candidate.height,
                tag,
                shader: candidate.shader,
                bytecode: instrumented.bytecode,
                slot: instrumented.uav_slot,
            });
        }
        if probes.is_empty() {
            continue;
        }
        match run_overdraw_batch(capture, frame, &frame_entry.commands, &probes, validate) {
            Ok(OverdrawBatchOutcome::Results(outcomes)) => {
                for (probe, outcome) in probes.iter().zip(outcomes) {
                    results[probe.index] = Some(outcome);
                }
            }
            Ok(OverdrawBatchOutcome::Overflow) => {
                if chunk.len() == 1 {
                    let candidate = &candidates[chunk[0]];
                    results[candidate.index] = Some(Err(format!(
                        "Direct3D 11 overdraw render target {}x{} overflowed the overdraw log capacity {capacity}",
                        candidate.width, candidate.height
                    )));
                } else {
                    let middle = chunk.len() / 2;
                    batches.push(chunk[..middle].to_vec());
                    batches.push(chunk[middle..].to_vec());
                }
            }
            Err(error) => {
                let message = error.to_string();
                for probe in &probes {
                    results[probe.index] = Some(Err(message.clone()));
                }
            }
        }
    }
    results
        .into_iter()
        .map(|result| {
            result.unwrap_or_else(|| Err("Direct3D 11 overdraw produced no result".to_owned()))
        })
        .collect()
}

enum OverdrawBatchOutcome {
    Results(Vec<Result<godray_model::OverdrawSamples, String>>),
    Overflow,
}

fn run_overdraw_batch(
    capture: &crate::d3d11::Capture,
    frame: u32,
    commands: &[md::Command],
    probes: &[OverdrawBatchProbe],
    validate: bool,
) -> Result<OverdrawBatchOutcome, Error> {
    let capacity = godray_shader::overdraw::log_capacity();
    let buffer_bytes = godray_shader::overdraw::log_buffer_bytes(capacity)
        .map_err(|error| windows_error(format!("Direct3D 11 overdraw log buffer: {error}")))?;
    let mut scene = Scene::new_instrumented(capture, validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    let buffer = create_log_probe_buffer(&scene.device, &scene.context, buffer_bytes)?;
    let mut alternates = Vec::with_capacity(probes.len());
    let mut pending = BTreeMap::new();
    for probe in probes {
        let alternate = match probe.shader {
            Some(shader_id) => {
                let shader = capture.shaders.get(&shader_id).ok_or_else(|| {
                    windows_error(format!("Direct3D 11 shader {} is missing", shader_id.raw()))
                })?;
                let linkage = match shader.class_linkage {
                    Some(id) => Some(scene.class_linkage(id)?),
                    None => None,
                };
                create_instrumented_shader(
                    &scene.device,
                    shader,
                    &probe.bytecode,
                    linkage.as_ref(),
                )?
            }
            None => create_instrumented_pixel_shader(&scene.device, &probe.bytecode, None)?,
        };
        pending.insert(
            probe.event,
            SceneOverdrawBatchProbe {
                shader: probe.shader,
                alternate: alternate.raw(),
                slot: probe.slot,
            },
        );
        alternates.push(alternate);
    }
    let max_event = probes
        .iter()
        .map(|probe| probe.event)
        .max()
        .expect("Direct3D 11 overdraw batch is not empty");
    let max_event = usize::try_from(max_event)
        .map_err(|_| windows_error("Direct3D 11 overdraw event exceeds this host"))?;
    scene.overdraw_batch = Some(SceneOverdrawBatch {
        uav: buffer.uav.clone(),
        probes: pending,
    });
    let context = scene.context.clone();
    scene.execute_commands(capture, &context, commands, None, Some(max_event), None)?;
    flush_context(&context);
    let bytes = read_log_probe_buffer(&scene.device, &context, &buffer, capacity)?;
    drop(alternates);
    if let Some(report) = scene.validation()
        && report.errors > 0
    {
        return Err(windows_error(format!(
            "Direct3D 11 overdraw raised {} validation error(s): {}",
            report.errors,
            report.messages.join("\n")
        )));
    }
    let events: Vec<godray_model::OverdrawLogEvent> = probes
        .iter()
        .map(|probe| godray_model::OverdrawLogEvent {
            tag: probe.tag,
            width: probe.width,
            height: probe.height,
        })
        .collect();
    match godray_model::decode_overdraw_log(&bytes, capacity, &events) {
        Ok(decoded) => Ok(OverdrawBatchOutcome::Results(
            decoded.into_iter().map(Ok).collect(),
        )),
        Err(error) if error == godray_model::OVERDRAW_LOG_OVERFLOW_MESSAGE => {
            Ok(OverdrawBatchOutcome::Overflow)
        }
        Err(error) => Ok(OverdrawBatchOutcome::Results(
            probes
                .iter()
                .map(|_| Err(format!("Direct3D 11 overdraw decoding: {error}")))
                .collect(),
        )),
    }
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
    let instrumented = godray_shader::dxbc::counts::instrument_reserved_with_lines(
        &shader.bytecode,
        0,
        lines.as_ref(),
    )
    .map_err(|error| windows_error(format!("Direct3D 11 shader instrumentation: {error}")))?;
    let buffer_bytes = usize::try_from(instrumented.plan.buffer_bytes())
        .map_err(|_| windows_error("Direct3D 11 instrumentation buffer size exceeds this host"))?;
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
    let counters = godray_shader::counts::decode(&instrumented.plan, &bytes).map_err(|error| {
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
