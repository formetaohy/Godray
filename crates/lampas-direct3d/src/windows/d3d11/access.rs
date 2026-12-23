use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_model::direct3d11 as md;
use lampas_shader::access::AccessSet;
use lampas_shader::access_trace::{BindingElementAccess, DynamicAccess, StageAccess};
use lampas_shader::dxbc::access_trace::SiteAccess;
use lampas_shader::reflect::ShaderStage;

use crate::file::Error;

use super::query::flush_context;
use super::replay::{Scene, SceneAccessBatch, SceneAccessBatchStage, SceneProbe, windows_error};
use super::shader::{
    create_instrumented_shader, create_probe_buffer, read_probe_buffer,
    resolve_on_demand_stage_shader, scan_bound_shader,
};

pub(crate) fn shader_stage(stage: md::ShaderStage) -> ShaderStage {
    match stage {
        md::ShaderStage::Vertex => ShaderStage::Vertex,
        md::ShaderStage::Pixel => ShaderStage::Fragment,
        md::ShaderStage::Compute => ShaderStage::Compute,
        md::ShaderStage::Geometry => ShaderStage::Geometry,
        md::ShaderStage::Hull => ShaderStage::TessellationControl,
        md::ShaderStage::Domain => ShaderStage::TessellationEvaluation,
    }
}

fn stages_for_command(command: &md::Command) -> Vec<md::ShaderStage> {
    match command {
        md::Command::Draw { .. }
        | md::Command::DrawIndexed { .. }
        | md::Command::DrawInstanced { .. }
        | md::Command::DrawIndexedInstanced { .. }
        | md::Command::DrawAuto
        | md::Command::DrawInstancedIndirect { .. }
        | md::Command::DrawIndexedInstancedIndirect { .. } => vec![
            md::ShaderStage::Vertex,
            md::ShaderStage::Hull,
            md::ShaderStage::Domain,
            md::ShaderStage::Geometry,
            md::ShaderStage::Pixel,
        ],
        md::Command::Dispatch { .. } | md::Command::DispatchIndirect { .. } => {
            vec![md::ShaderStage::Compute]
        }
        _ => Vec::new(),
    }
}

fn unresolved_stage(stage: ShaderStage) -> (StageAccess, u32) {
    (
        StageAccess {
            stage,
            bindings: Vec::new(),
            heaps: Vec::new(),
            addresses: Vec::new(),
            unresolved: true,
            truncated: false,
        },
        0,
    )
}

fn probe_stage(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: md::ShaderStage,
    validate: bool,
) -> Result<Option<(StageAccess, u32)>, Error> {
    let Some((shader_id, shader)) = resolve_on_demand_stage_shader(
        capture,
        frame,
        event,
        stage,
        "Direct3D 11 dynamic access trace",
    )?
    else {
        return Ok(None);
    };
    let stage_kind = shader_stage(stage);
    let static_access =
        lampas_shader::access::dxbc(&shader.bytecode).filter(|access| access.complete);
    let instrumented = match lampas_shader::dxbc::access_trace::instrument(&shader.bytecode) {
        Ok(instrumented) => instrumented,
        Err(_) => return Ok(Some(unresolved_stage(stage_kind))),
    };
    if instrumented.unresolved {
        return Ok(Some(unresolved_stage(stage_kind)));
    }
    if instrumented.sites.is_empty() {
        let mut access = StageAccess {
            stage: stage_kind,
            bindings: Vec::new(),
            heaps: Vec::new(),
            addresses: Vec::new(),
            unresolved: false,
            truncated: false,
        };
        crate::windows::com::validate_access_stage(&mut access, static_access.as_ref());
        return Ok(Some((access, 0)));
    }
    let frame_entry = capture.check_replayable(frame)?;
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
    let initial = vec![0u8; instrumented.buffer_bytes as usize];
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
            "Direct3D 11 dynamic access trace raised {} validation error(s): {}",
            report.errors,
            report.messages.join("\n")
        )));
    }
    let decoded = lampas_shader::dxbc::access_trace::decode(&bytes, &instrumented.sites).map_err(
        |error| {
            windows_error(format!(
                "Direct3D 11 dynamic access trace decoding: {error}"
            ))
        },
    )?;
    let mut access = StageAccess {
        stage: stage_kind,
        bindings: decoded
            .accesses
            .iter()
            .map(|site| BindingElementAccess {
                binding: site.binding,
                element: 0,
                access: site.access,
            })
            .collect(),
        heaps: Vec::new(),
        addresses: Vec::new(),
        unresolved: false,
        truncated: false,
    };
    crate::windows::com::validate_access_stage(&mut access, static_access.as_ref());
    Ok(Some((access, decoded.total)))
}

pub fn dynamic_access(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    validate: bool,
) -> Result<DynamicAccess, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(
            "Direct3D 11 dynamic access trace event ids start at 1",
        ));
    }
    let command = frame_entry
        .commands
        .get(event as usize - 1)
        .ok_or_else(|| windows_error(format!("Direct3D 11 frame {frame} has no event {event}")))?;
    let stages = stages_for_command(command);
    if stages.is_empty() {
        return Ok(DynamicAccess::default());
    }
    let mut result = DynamicAccess::default();
    for stage in stages {
        let Some((stage_access, total)) = probe_stage(capture, frame, event, stage, validate)?
        else {
            continue;
        };
        result.total = result.total.saturating_add(total);
        result.stages.push(stage_access);
    }
    result.stages.sort_by_key(|entry| entry.stage.vulkan_flag());
    Ok(result)
}

struct PlannedAccessStage {
    stage: md::ShaderStage,
    shader: ObjectId,
    bytecode: Vec<u8>,
    sites: Vec<SiteAccess>,
    uav_slot: u32,
    offset: u32,
    length: u32,
    static_access: Option<AccessSet>,
}

struct PlannedAccessEvent {
    event: u32,
    stages: Vec<PlannedAccessStage>,
    direct: Vec<StageAccess>,
}

fn unresolved_access_stage(stage: ShaderStage) -> StageAccess {
    StageAccess {
        stage,
        bindings: Vec::new(),
        heaps: Vec::new(),
        addresses: Vec::new(),
        unresolved: true,
        truncated: false,
    }
}

fn run_access_batch(
    capture: &crate::d3d11::Capture,
    frame: u32,
    commands: &[md::Command],
    planned: &[PlannedAccessEvent],
    total_bytes: u32,
    validate: bool,
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    let total_size = usize::try_from(total_bytes)
        .map_err(|_| windows_error("Direct3D 11 access trace batch buffer exceeds this host"))?;
    let mut scene = Scene::new(capture, validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    let initial = vec![0u8; total_size];
    let buffer = create_probe_buffer(&scene.device, &initial)?;
    let mut alternates = Vec::new();
    let mut events = BTreeMap::new();
    for event in planned {
        let mut stages = Vec::with_capacity(event.stages.len());
        for stage in &event.stages {
            let shader = capture.shaders.get(&stage.shader).ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 11 shader {} is missing",
                    stage.shader.raw()
                ))
            })?;
            let linkage = match shader.class_linkage {
                Some(id) => Some(scene.class_linkage(id)?),
                None => None,
            };
            let alternate = create_instrumented_shader(
                &scene.device,
                shader,
                &stage.bytecode,
                linkage.as_ref(),
            )?;
            stages.push(SceneAccessBatchStage {
                stage: stage.stage,
                shader: stage.shader,
                alternate: alternate.raw(),
                slot: stage.uav_slot,
            });
            alternates.push(alternate);
        }
        events.insert(event.event, stages);
    }
    let max_event = planned
        .last()
        .map(|event| event.event)
        .ok_or_else(|| windows_error("Direct3D 11 access trace batch is empty"))?;
    let max_event = usize::try_from(max_event)
        .map_err(|_| windows_error("Direct3D 11 access trace event exceeds this host"))?;
    scene.access_batch = Some(SceneAccessBatch {
        uav: buffer.uav.clone(),
        events,
    });
    let context = scene.context.clone();
    scene.execute_commands(capture, &context, commands, None, Some(max_event), None)?;
    flush_context(&context);
    let bytes = read_probe_buffer(&context, &buffer)?;
    drop(alternates);
    if let Some(report) = scene.validation()
        && report.errors > 0
    {
        return Err(windows_error(format!(
            "Direct3D 11 dynamic access trace raised {} validation error(s): {}",
            report.errors,
            report.messages.join("\n")
        )));
    }
    let mut results = BTreeMap::new();
    for event in planned {
        let mut stages = event.direct.clone();
        let mut total = 0u32;
        for stage in &event.stages {
            let start = usize::try_from(stage.offset)
                .map_err(|_| windows_error("Direct3D 11 access trace offset exceeds this host"))?;
            let length = usize::try_from(stage.length)
                .map_err(|_| windows_error("Direct3D 11 access trace length exceeds this host"))?;
            let end = start
                .checked_add(length)
                .ok_or_else(|| windows_error("Direct3D 11 access trace range overflows"))?;
            let slice = bytes.get(start..end).ok_or_else(|| {
                windows_error("Direct3D 11 access trace batch output is truncated")
            })?;
            let decoded = lampas_shader::dxbc::access_trace::decode(slice, &stage.sites).map_err(
                |error| {
                    windows_error(format!(
                        "Direct3D 11 dynamic access trace decoding: {error}"
                    ))
                },
            )?;
            let mut access = StageAccess {
                stage: shader_stage(stage.stage),
                bindings: decoded
                    .accesses
                    .iter()
                    .map(|site| BindingElementAccess {
                        binding: site.binding,
                        element: 0,
                        access: site.access,
                    })
                    .collect(),
                heaps: Vec::new(),
                addresses: Vec::new(),
                unresolved: false,
                truncated: false,
            };
            crate::windows::com::validate_access_stage(&mut access, stage.static_access.as_ref());
            total = total.saturating_add(decoded.total);
            stages.push(access);
        }
        stages.sort_by_key(|entry| entry.stage.vulkan_flag());
        results.insert(
            event.event,
            DynamicAccess {
                total,
                stages,
                truncated: false,
            },
        );
    }
    Ok(results)
}

pub fn dynamic_access_frame(
    capture: &crate::d3d11::Capture,
    frame: u32,
    validate: bool,
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    dynamic_access_frame_selected(capture, frame, None, validate)
}

pub fn dynamic_access_frame_events(
    capture: &crate::d3d11::Capture,
    frame: u32,
    events: &[u32],
    validate: bool,
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    let selection: std::collections::BTreeSet<u32> = events.iter().copied().collect();
    dynamic_access_frame_selected(capture, frame, Some(&selection), validate)
}

fn dynamic_access_frame_selected(
    capture: &crate::d3d11::Capture,
    frame: u32,
    selection: Option<&std::collections::BTreeSet<u32>>,
    validate: bool,
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let commands = &frame_entry.commands;
    let mut results = BTreeMap::new();
    let mut fallback = Vec::new();
    let mut planned = Vec::new();
    let mut static_cache: BTreeMap<ObjectId, Option<AccessSet>> = BTreeMap::new();
    let mut bound: [Option<ObjectId>; 6] = [None; 6];
    let mut cursor = 0usize;
    let mut total_bytes = 0u32;
    let all_stages = [
        md::ShaderStage::Vertex,
        md::ShaderStage::Pixel,
        md::ShaderStage::Compute,
        md::ShaderStage::Geometry,
        md::ShaderStage::Hull,
        md::ShaderStage::Domain,
    ];
    for (index, command) in commands.iter().enumerate() {
        let event = index as u32 + 1;
        let active_stages = stages_for_command(command);
        if active_stages.is_empty() {
            continue;
        }
        if let Some(selected) = selection
            && !selected.contains(&event)
        {
            continue;
        }
        for stage in all_stages {
            scan_bound_shader(
                capture,
                &commands[cursor..index],
                stage,
                "Direct3D 11 dynamic access trace",
                &mut bound[stage.code() as usize],
            )?;
        }
        cursor = index + 1;
        let mut active = Vec::new();
        for stage in active_stages {
            let Some(shader_id) = bound[stage.code() as usize] else {
                continue;
            };
            let shader = capture.shaders.get(&shader_id).ok_or_else(|| {
                windows_error(format!("Direct3D 11 shader {} is missing", shader_id.raw()))
            })?;
            if shader.stage != stage {
                return Err(windows_error(format!(
                    "Direct3D 11 shader {} is a {} shader, not {}",
                    shader_id.raw(),
                    shader.stage.name(),
                    stage.name()
                )));
            }
            active.push((stage, shader_id, shader));
        }
        if active.is_empty() {
            continue;
        }
        let mut combined_used = 0u32;
        let mut masks_valid = true;
        for (_, _, shader) in &active {
            match lampas_shader::dxbc::access_trace::used_uav_mask(&shader.bytecode) {
                Ok(mask) => combined_used |= mask,
                Err(_) => {
                    masks_valid = false;
                    break;
                }
            }
        }
        if !masks_valid {
            fallback.push(event);
            continue;
        }
        let event_start_bytes = total_bytes;
        let mut chosen = 0u32;
        let mut direct = Vec::new();
        let mut probe_stages = Vec::new();
        let mut event_fallback = false;
        for (stage, shader_id, shader) in active {
            let static_access = static_cache
                .entry(shader_id)
                .or_insert_with(|| {
                    lampas_shader::access::dxbc(&shader.bytecode).filter(|access| access.complete)
                })
                .clone();
            let reserved = combined_used | chosen;
            let base_offset = total_bytes;
            let instrumented = match lampas_shader::dxbc::access_trace::instrument_reserved_offset(
                &shader.bytecode,
                reserved,
                base_offset,
            ) {
                Ok(instrumented) => instrumented,
                Err(_) => {
                    event_fallback = true;
                    break;
                }
            };
            if instrumented.unresolved {
                direct.push(unresolved_access_stage(shader_stage(stage)));
                continue;
            }
            if instrumented.sites.is_empty() {
                let mut access = StageAccess {
                    stage: shader_stage(stage),
                    bindings: Vec::new(),
                    heaps: Vec::new(),
                    addresses: Vec::new(),
                    unresolved: false,
                    truncated: false,
                };
                crate::windows::com::validate_access_stage(&mut access, static_access.as_ref());
                direct.push(access);
                continue;
            }
            let Some(next_bytes) = base_offset.checked_add(instrumented.buffer_bytes) else {
                event_fallback = true;
                break;
            };
            chosen |= 1 << instrumented.uav_slot;
            total_bytes = next_bytes;
            probe_stages.push(PlannedAccessStage {
                stage,
                shader: shader_id,
                bytecode: instrumented.bytecode,
                sites: instrumented.sites,
                uav_slot: instrumented.uav_slot,
                offset: base_offset,
                length: instrumented.buffer_bytes,
                static_access,
            });
        }
        if event_fallback {
            total_bytes = event_start_bytes;
            fallback.push(event);
            continue;
        }
        if probe_stages.is_empty() {
            let mut stages = direct;
            stages.sort_by_key(|entry| entry.stage.vulkan_flag());
            results.insert(
                event,
                DynamicAccess {
                    total: 0,
                    stages,
                    truncated: false,
                },
            );
            continue;
        }
        planned.push(PlannedAccessEvent {
            event,
            stages: probe_stages,
            direct,
        });
    }
    if !planned.is_empty() {
        let batched = run_access_batch(capture, frame, commands, &planned, total_bytes, validate)?;
        results.extend(batched);
    }
    for event in fallback {
        let trace = dynamic_access(capture, frame, event, validate)?;
        if !trace.stages.is_empty() {
            results.insert(event, trace);
        }
    }
    Ok(results)
}
