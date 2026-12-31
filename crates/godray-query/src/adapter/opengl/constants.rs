use std::path::PathBuf;

use godray_direct3d::opengl::Capture;
use godray_model::opengl as md;
use godray_shader::ShaderStage;

use crate::adapter::Error;
use crate::adapter::opengl::report::{GlState, apply_state_command};
use crate::constants::{ConstantBinding, ConstantKind, Constants};

pub fn constants_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    pdb_dirs: &[PathBuf],
) -> Result<String, Error> {
    Ok(crate::constants::constants_text(&constants_report(
        capture,
        frame,
        event,
        stage_filter,
        pdb_dirs,
    )?))
}

pub fn constants_text_with_dynamic(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    pdb_dirs: &[PathBuf],
    _dynamic: Option<&godray_shader::access_trace::DynamicAccess>,
) -> Result<String, Error> {
    constants_text(capture, frame, event, stage_filter, pdb_dirs)
}

pub fn constants_report(
    capture: &Capture,
    frame: u32,
    event: u32,
    _stage_filter: Option<ShaderStage>,
    _pdb_dirs: &[PathBuf],
) -> Result<Constants, Error> {
    constants_report_with_dynamic(capture, frame, event, None, &[], None)
}

pub fn constants_report_with_dynamic(
    capture: &Capture,
    frame: u32,
    event: u32,
    _stage_filter: Option<ShaderStage>,
    _pdb_dirs: &[PathBuf],
    _dynamic: Option<&godray_shader::access_trace::DynamicAccess>,
) -> Result<Constants, Error> {
    let entry = capture
        .frames
        .get(&frame)
        .ok_or_else(|| Error::UnsupportedQuery(format!("frame {frame} is missing")))?;
    let command = entry
        .commands
        .get(event.saturating_sub(1) as usize)
        .filter(|_| event != 0)
        .ok_or_else(|| Error::MissingEvent {
            path: capture.path.clone(),
            event,
        })?;
    let mut state = GlState::new(capture);
    for candidate in &entry.commands[..event as usize - 1] {
        apply_state_command(capture, &mut state, candidate);
    }
    apply_state_command(capture, &mut state, command);
    let program = state.current_program;
    let mut bindings = Vec::new();
    if !program.is_none()
        && let Some(info) = capture.programs.get(&program)
    {
        for uniform in &info.uniforms {
            let Some(value) = state.uniforms.get(&(program, uniform.location)) else {
                continue;
            };
            let type_name = md::names::uniform_type_name(uniform.kind);
            bindings.push(ConstantBinding {
                stage: "all".to_owned(),
                node: None,
                kind: ConstantKind::Inline,
                set: Some(0),
                binding: Some(uniform.location.max(0) as u32),
                bank: None,
                name: uniform.name.clone(),
                resource: None,
                offset: 0,
                size: value.data.len() as u64,
                layout: None,
                bytes: Some(value.data.clone()),
                issue: Some(format!("{type_name} count {}", value.count)),
                access: None,
            });
        }
    }
    Ok(Constants {
        frame,
        event,
        bindings,
        elements: Vec::new(),
    })
}
