use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use lampas_core::ObjectId;
use lampas_direct3d::d3d11::Capture;
use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;
use lampas_shader::ShaderStage;

use crate::adapter::Error;
use crate::adapter::debug::DebugSearch;
use crate::constants::{ConstantBinding, ConstantKind, Constants};

#[derive(Clone, Copy)]
struct BoundConstantBuffer {
    buffer: ObjectId,
    first_constant: u32,
    num_constants: Option<u32>,
}

#[derive(Clone)]
struct ConstantState {
    shaders: [Option<ObjectId>; 6],
    constant_buffers: [BTreeMap<u32, BoundConstantBuffer>; 6],
}

impl Default for ConstantState {
    fn default() -> Self {
        Self {
            shaders: [None; 6],
            constant_buffers: std::array::from_fn(|_| BTreeMap::new()),
        }
    }
}

fn stage_index(stage: md::ShaderStage) -> usize {
    stage.code() as usize
}

fn apply_command(capture: &Capture, state: &mut ConstantState, command: &md::Command, depth: u32) {
    match command {
        md::Command::SetShader { stage, shader, .. } => {
            state.shaders[stage_index(*stage)] = *shader;
        }
        md::Command::SetConstantBuffers {
            stage,
            start_slot,
            buffers,
        } => {
            let slots = &mut state.constant_buffers[stage_index(*stage)];
            for (offset, buffer) in buffers.iter().enumerate() {
                let slot = start_slot + offset as u32;
                match buffer {
                    Some(buffer) => {
                        slots.insert(
                            slot,
                            BoundConstantBuffer {
                                buffer: *buffer,
                                first_constant: 0,
                                num_constants: None,
                            },
                        );
                    }
                    None => {
                        slots.remove(&slot);
                    }
                }
            }
        }
        md::Command::SetConstantBufferRanges {
            stage,
            start_slot,
            buffers,
            first_constants,
            num_constants,
        } => {
            let slots = &mut state.constant_buffers[stage_index(*stage)];
            for (offset, buffer) in buffers.iter().enumerate() {
                let slot = start_slot + offset as u32;
                match buffer {
                    Some(buffer) => {
                        let first_constant = first_constants.get(offset).copied().unwrap_or(0);
                        let count = num_constants.get(offset).copied().unwrap_or(u32::MAX);
                        slots.insert(
                            slot,
                            BoundConstantBuffer {
                                buffer: *buffer,
                                first_constant,
                                num_constants: (count != u32::MAX).then_some(count),
                            },
                        );
                    }
                    None => {
                        slots.remove(&slot);
                    }
                }
            }
        }
        md::Command::ClearState => *state = ConstantState::default(),
        md::Command::ExecuteCommandList {
            list,
            restore_state,
        } => {
            if depth < 8
                && let Some(definition) = capture.command_lists.get(list)
            {
                let mut inner = state.clone();
                for command in &definition.commands {
                    apply_command(capture, &mut inner, command, depth + 1);
                }
                if !*restore_state {
                    *state = inner;
                }
            }
        }
        _ => {}
    }
}

fn is_draw_or_dispatch(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::Draw { .. }
            | md::Command::DrawIndexed { .. }
            | md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DrawAuto
            | md::Command::DrawInstancedIndirect { .. }
            | md::Command::DrawIndexedInstancedIndirect { .. }
            | md::Command::Dispatch { .. }
            | md::Command::DispatchIndirect { .. }
    )
}

fn map_stage(stage: md::ShaderStage) -> ShaderStage {
    match stage {
        md::ShaderStage::Vertex => ShaderStage::Vertex,
        md::ShaderStage::Pixel => ShaderStage::Fragment,
        md::ShaderStage::Compute => ShaderStage::Compute,
        md::ShaderStage::Geometry => ShaderStage::Geometry,
        md::ShaderStage::Hull => ShaderStage::TessellationControl,
        md::ShaderStage::Domain => ShaderStage::TessellationEvaluation,
    }
}

fn buffer_width(capture: &Capture, resource: ObjectId) -> Option<u64> {
    match &capture.resources.get(&resource)?.resource.kind {
        md::ResourceKind::Buffer(buffer) => Some(u64::from(buffer.byte_width)),
        _ => None,
    }
}

fn written_before(capture: &Capture, frame: u32, event: u32) -> BTreeSet<ObjectId> {
    let query = super::query_frame(capture, frame);
    let mut written = BTreeSet::new();
    for candidate in &query.events {
        if candidate.id >= event {
            continue;
        }
        for access in &candidate.accesses {
            if access.access.is_write() {
                written.insert(access.resource);
            }
        }
    }
    written
}

pub fn constants_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    pdb_dirs: &[PathBuf],
) -> Result<String, Error> {
    constants_text_with_dynamic(capture, frame, event, stage_filter, pdb_dirs, None)
}

pub fn constants_text_with_dynamic(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    pdb_dirs: &[PathBuf],
    dynamic: Option<&lampas_shader::access_trace::DynamicAccess>,
) -> Result<String, Error> {
    let constants =
        constants_report_with_dynamic(capture, frame, event, stage_filter, pdb_dirs, dynamic)?;
    Ok(crate::constants::constants_text(&constants))
}

pub fn constants_report(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    pdb_dirs: &[PathBuf],
) -> Result<Constants, Error> {
    constants_report_with_dynamic(capture, frame, event, stage_filter, pdb_dirs, None)
}

pub fn constants_report_with_dynamic(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    pdb_dirs: &[PathBuf],
    dynamic: Option<&lampas_shader::access_trace::DynamicAccess>,
) -> Result<Constants, Error> {
    let entry = capture.frames.get(&frame).ok_or(Error::Direct3D(
        lampas_direct3d::file::Error::MissingFrame { frame },
    ))?;
    let command = entry
        .commands
        .get(event.saturating_sub(1) as usize)
        .filter(|_| event != 0)
        .ok_or_else(|| Error::MissingEvent {
            path: capture.path.clone(),
            event,
        })?;
    if !is_draw_or_dispatch(command) {
        return Err(Error::UnsupportedQuery(format!(
            "event {event} is not a draw or dispatch"
        )));
    }
    let mut state = ConstantState::default();
    for command in entry.commands.iter().take(event as usize - 1) {
        apply_command(capture, &mut state, command, 0);
    }
    let written = written_before(capture, frame, event);
    let mut bindings = Vec::new();
    let mut needed = BTreeSet::new();
    let mut resolved = Vec::new();
    let mut stage_access = BTreeMap::new();
    let search = DebugSearch::new(&capture.path, &capture.debug_files, pdb_dirs);
    for stage in [
        md::ShaderStage::Vertex,
        md::ShaderStage::Pixel,
        md::ShaderStage::Compute,
        md::ShaderStage::Geometry,
        md::ShaderStage::Hull,
        md::ShaderStage::Domain,
    ] {
        let mapped = map_stage(stage);
        if stage_filter.is_some_and(|requested| requested != mapped) {
            continue;
        }
        let Some(shader_id) = state.shaders[stage_index(stage)] else {
            continue;
        };
        let Some(shader) = capture.shaders.get(&shader_id) else {
            continue;
        };
        stage_access.insert(
            mapped.name().to_owned(),
            super::super::shader_access::direct3d(&shader.bytecode)
                .filter(|access| access.complete),
        );
        let reflection = match search.reflect(&shader.bytecode, mapped) {
            Ok(Some(reflection)) => reflection,
            Ok(None) => {
                bindings.push(ConstantBinding {
                    stage: mapped.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: None,
                    binding: None,
                    bank: None,
                    node: None,
                    name: String::new(),
                    resource: None,
                    offset: 0,
                    size: 0,
                    layout: None,
                    bytes: None,
                    issue: Some("shader has no RDEF reflection chunk".to_owned()),
                    access: None,
                });
                continue;
            }
            Err(error) => {
                bindings.push(ConstantBinding {
                    stage: mapped.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: None,
                    binding: None,
                    bank: None,
                    node: None,
                    name: String::new(),
                    resource: None,
                    offset: 0,
                    size: 0,
                    layout: None,
                    bytes: None,
                    issue: Some(error),
                    access: None,
                });
                continue;
            }
        };
        for buffer in &reflection.constant_buffers {
            let layout = buffer.layout.clone();
            let bound = state.constant_buffers[stage_index(stage)]
                .get(&buffer.register)
                .copied();
            let Some(bound) = bound else {
                bindings.push(ConstantBinding {
                    stage: mapped.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: Some(buffer.space),
                    binding: Some(buffer.register),
                    bank: None,
                    node: None,
                    name: buffer.name.clone(),
                    resource: None,
                    offset: 0,
                    size: u64::from(layout.size()),
                    layout: Some(layout),
                    bytes: None,
                    issue: Some("constant buffer slot is not bound".to_owned()),
                    access: None,
                });
                continue;
            };
            let offset = u64::from(bound.first_constant) * 16;
            let requested = bound
                .num_constants
                .map(|count| u64::from(count) * 16)
                .unwrap_or_else(|| u64::from(layout.size()));
            let limit = buffer_width(capture, bound.buffer).unwrap_or(0);
            let effective = if offset >= limit {
                0
            } else {
                offset.saturating_add(requested).min(limit) - offset
            };
            needed.insert(bound.buffer);
            let issue = (effective < requested).then(|| {
                format!(
                    "buffer {} holds {limit} bytes, shorter than the requested constant range at offset {offset}",
                    bound.buffer.raw()
                )
            });
            resolved.push((bindings.len(), bound.buffer, offset, effective));
            bindings.push(ConstantBinding {
                stage: mapped.name().to_owned(),
                kind: ConstantKind::ConstantBuffer,
                set: Some(buffer.space),
                binding: Some(buffer.register),
                bank: None,
                node: None,
                name: buffer.name.clone(),
                resource: Some(bound.buffer),
                offset,
                size: requested,
                layout: Some(layout),
                bytes: None,
                issue,
                access: None,
            });
        }
    }
    let mut contents: BTreeMap<ObjectId, Vec<u8>> = BTreeMap::new();
    let replay: Vec<ObjectId> = needed
        .iter()
        .copied()
        .filter(|buffer| written.contains(buffer))
        .collect();
    for buffer in needed
        .iter()
        .copied()
        .filter(|buffer| !written.contains(buffer))
    {
        if let Some(data) = capture.content(frame, buffer, ContentStage::Start) {
            contents.insert(buffer, data.to_vec());
        }
    }
    if !replay.is_empty() {
        let outcome = lampas_direct3d::windows::replay_d3d11(
            capture,
            frame,
            &lampas_direct3d::windows::ReplayOptions {
                compare: false,
                validate: false,
                boundary: Some(event.saturating_sub(1)),
                readback: replay,
                variant: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        contents.extend(outcome.readback);
    }
    for (binding_index, buffer, offset, effective) in resolved {
        let Some(data) = contents.get(&buffer) else {
            if bindings[binding_index].issue.is_none() {
                bindings[binding_index].issue =
                    Some("buffer content is unavailable in the capture".to_owned());
            }
            continue;
        };
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let end = start.saturating_add(usize::try_from(effective).unwrap_or(usize::MAX));
        if let Some(bytes) = data.get(start..end) {
            bindings[binding_index].bytes = Some(bytes.to_vec());
        }
    }
    crate::adapter::shader_access::annotate_constants(
        &mut bindings,
        &stage_access,
        lampas_shader::access::BindingClass::ConstantBuffer,
    );
    let mut elements = Vec::new();
    if let Some(dynamic) = dynamic {
        let validated = super::access::validated_stages(dynamic);
        for binding in &mut bindings {
            if !matches!(
                binding.kind,
                ConstantKind::ConstantBuffer | ConstantKind::RootConstants
            ) {
                continue;
            }
            let (Some(set), Some(slot)) = (binding.set, binding.binding) else {
                continue;
            };
            let Some(shader_stage) =
                crate::adapter::direct3d::access::stage_by_name(&binding.stage)
            else {
                continue;
            };
            let Some(stage_access) = validated.iter().find(|entry| entry.stage == shader_stage)
            else {
                continue;
            };
            let role = stage_access.bindings.iter().find(|entry| {
                entry.binding.class == lampas_shader::access::BindingClass::ConstantBuffer
                    && entry.binding.space == set
                    && entry.binding.binding.checked_add(entry.element) == Some(slot)
            });
            binding.access = Some(
                role.map(|entry| crate::BindingAccess::from_shader(entry.access))
                    .unwrap_or(crate::BindingAccess::Unused),
            );
        }
        for stage_access in validated {
            for entry in &stage_access.bindings {
                if entry.binding.class != lampas_shader::access::BindingClass::ConstantBuffer {
                    continue;
                }
                elements.push(crate::constants::ConstantElementAccess {
                    stage: stage_access.stage.name().to_owned(),
                    set: entry.binding.space,
                    binding: entry.binding.binding,
                    element: entry.element,
                    access: crate::BindingAccess::from_shader(entry.access),
                });
            }
        }
    }
    Ok(Constants {
        frame,
        event,
        bindings,
        elements,
    })
}
