use godray_core::ObjectId;
use godray_model::direct3d11 as md;
use godray_shader::message::{HEADER_BYTES, MAX_CAPACITY, RECORD_BYTES, decode_records};

use crate::file::Error;
use crate::windows::ShaderMessages;

use super::query::flush_context;
use super::replay::{Scene, SceneProbe, is_draw_command, windows_error};
use super::shader::{
    create_instrumented_shader, create_probe_buffer, read_probe_buffer,
    resolve_on_demand_stage_shader, scan_bound_shader,
};

fn is_dispatch_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::Dispatch { .. } | md::Command::DispatchIndirect { .. }
    )
}

fn event_pipeline(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
) -> Result<ObjectId, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(
            "Direct3D 11 shader messages event ids start at 1",
        ));
    }
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < frame_entry.commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 11 frame {frame} has no event {event}")))?;
    let command = &frame_entry.commands[index];
    let purpose = "Direct3D 11 shader messages";
    let mut pipeline = None;
    if is_dispatch_command(command) {
        scan_bound_shader(
            capture,
            &frame_entry.commands[..index],
            md::ShaderStage::Compute,
            purpose,
            &mut pipeline,
        )?;
    } else {
        scan_bound_shader(
            capture,
            &frame_entry.commands[..index],
            md::ShaderStage::Vertex,
            purpose,
            &mut pipeline,
        )?;
        if pipeline.is_none() {
            scan_bound_shader(
                capture,
                &frame_entry.commands[..index],
                md::ShaderStage::Compute,
                purpose,
                &mut pipeline,
            )?;
        }
    }
    Ok(pipeline.unwrap_or(ObjectId::NONE))
}

fn stages_for_event(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
) -> Result<Vec<md::ShaderStage>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(
            "Direct3D 11 shader messages event ids start at 1",
        ));
    }
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < frame_entry.commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 11 frame {frame} has no event {event}")))?;
    let command = &frame_entry.commands[index];
    if is_dispatch_command(command) {
        Ok(vec![md::ShaderStage::Compute])
    } else if is_draw_command(command) {
        Ok(vec![
            md::ShaderStage::Vertex,
            md::ShaderStage::Hull,
            md::ShaderStage::Domain,
            md::ShaderStage::Geometry,
            md::ShaderStage::Pixel,
        ])
    } else {
        Err(windows_error(format!(
            "Direct3D 11 shader messages requires a draw or dispatch event, but event {event} is not"
        )))
    }
}

pub fn messages(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: Option<md::ShaderStage>,
    validate: bool,
    capacity: u32,
) -> Result<ShaderMessages, Error> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(windows_error(format!(
            "shader message capacity {capacity} is outside 1..={MAX_CAPACITY}"
        )));
    }
    let stages = match stage {
        Some(stage) => vec![stage],
        None => stages_for_event(capture, frame, event)?,
    };
    let pipeline = event_pipeline(capture, frame, event)?;
    let mut sites = Vec::new();
    let mut records = Vec::new();
    let mut truncated = false;
    for stage in stages {
        let Some((shader_id, shader)) = resolve_on_demand_stage_shader(
            capture,
            frame,
            event,
            stage,
            "Direct3D 11 shader messages",
        )?
        else {
            continue;
        };
        let stage_kind = super::access::shader_stage(stage);
        let lines =
            crate::debug::shader_lines(&capture.path, &capture.debug_files, &shader.bytecode);
        let Some(instrumented) = godray_shader::dxbc::message::instrument_reserved_with_lines(
            &shader.bytecode,
            stage_kind,
            sites.len() as u32,
            capacity,
            0,
            lines.as_ref(),
        )
        .map_err(|error| {
            windows_error(format!(
                "Direct3D 11 shader {} message instrumentation: {error}",
                shader_id.raw()
            ))
        })?
        else {
            continue;
        };
        let frame_entry = capture.check_replayable(frame)?;
        let total_bytes =
            u32::try_from(u64::from(HEADER_BYTES) + u64::from(capacity) * u64::from(RECORD_BYTES))
                .map_err(|_| {
                    windows_error("Direct3D 11 shader message buffer size exceeds 4 GiB")
                })?;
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
        let initial = vec![0u8; total_bytes as usize];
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
                "Direct3D 11 shader messages raised {} validation error(s): {}",
                report.errors,
                report.messages.join("\n")
            )));
        }
        let (stage_records, stage_truncated) =
            decode_records(&instrumented.sites, &bytes, capacity).map_err(|error| {
                windows_error(format!("Direct3D 11 shader message decoding: {error}"))
            })?;
        sites.extend(instrumented.sites);
        records.extend(stage_records);
        truncated |= stage_truncated;
    }
    Ok(ShaderMessages {
        event,
        pipeline,
        sites,
        records,
        capacity,
        truncated,
    })
}
