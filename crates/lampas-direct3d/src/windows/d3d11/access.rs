use std::collections::BTreeMap;

use lampas_model::direct3d11 as md;
use lampas_shader::access_trace::{BindingElementAccess, DynamicAccess, StageAccess};
use lampas_shader::reflect::ShaderStage;

use crate::file::Error;

use super::query::flush_context;
use super::replay::{Scene, SceneProbe, windows_error};
use super::shader::{
    create_instrumented_shader, create_probe_buffer, read_probe_buffer,
    resolve_on_demand_stage_shader,
};

fn shader_stage(stage: md::ShaderStage) -> ShaderStage {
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

fn validate_stage(
    stage: &mut StageAccess,
    static_access: Option<&lampas_shader::access::AccessSet>,
) {
    if stage.unresolved {
        return;
    }
    let Some(access) = static_access.filter(|access| access.complete) else {
        stage.unresolved = true;
        return;
    };
    for entry in &stage.bindings {
        let Some(register) = entry.binding.binding.checked_add(entry.element) else {
            stage.unresolved = true;
            return;
        };
        let Some(role) = access.access(entry.binding.class, entry.binding.space, register) else {
            stage.unresolved = true;
            return;
        };
        if (entry.access.read && !role.read) || (entry.access.write && !role.write) {
            stage.unresolved = true;
            return;
        }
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
        validate_stage(&mut access, static_access.as_ref());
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
    validate_stage(&mut access, static_access.as_ref());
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

pub fn dynamic_access_frame(
    capture: &crate::d3d11::Capture,
    frame: u32,
    validate: bool,
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let events: Vec<u32> = frame_entry
        .commands
        .iter()
        .enumerate()
        .filter(|(_, command)| !stages_for_command(command).is_empty())
        .map(|(index, _)| index as u32 + 1)
        .collect();
    let mut traces = BTreeMap::new();
    for event in events {
        let trace = dynamic_access(capture, frame, event, validate)?;
        if !trace.stages.is_empty() {
            traces.insert(event, trace);
        }
    }
    Ok(traces)
}
