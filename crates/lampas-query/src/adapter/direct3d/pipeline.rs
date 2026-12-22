use std::collections::BTreeMap;

use lampas_direct3d::file::Capture;
use lampas_image::PixelFormat;
use lampas_model::direct3d as md;

use super::state::D3d12State;
use super::stateobject::resolve_generic_program;
use crate::EventKind;
use crate::pipeline::{
    PipelineIssue, ShaderInput, VertexAttribute, VertexBuffer, dedupe_pipeline_issues,
    draw_state_issues, unbound_binding_issues, vertex_input_issues,
};
use crate::view::GeometryStageColumnView;

fn shader_inputs(inputs: &[GeometryStageColumnView]) -> Vec<ShaderInput> {
    inputs
        .iter()
        .filter(|column| column.builtin.is_none())
        .filter_map(|column| {
            let semantic = column.semantic.as_deref()?;
            Some(ShaderInput::new(semantic, column.name.clone()))
        })
        .collect()
}

fn vertex_layout(capture: &Capture, state: &D3d12State) -> Option<Vec<md::InputElement>> {
    if let Some(pipeline) = state.pipeline {
        return capture
            .pipelines
            .get(&pipeline)
            .and_then(md::PipelineDesc::graphics)
            .map(|graphics| graphics.input_layout.to_vec());
    }
    resolve_generic_program(capture, state)
        .ok()
        .flatten()
        .map(|program| program.input_layout)
}

fn vertex_issues(
    capture: &Capture,
    frame: u32,
    event: u32,
    command: Option<&md::Command>,
) -> Vec<PipelineIssue> {
    let Some(stage) = super::interface_stages(capture, frame, event)
        .into_iter()
        .find(|stage| stage.stage == "vertex")
    else {
        return Vec::new();
    };
    let inputs = shader_inputs(&stage.inputs);
    if inputs.is_empty() {
        return Vec::new();
    }
    let Ok(state) = D3d12State::state_at(capture, frame, event) else {
        return Vec::new();
    };
    let Some(layout) = vertex_layout(capture, &state) else {
        return Vec::new();
    };
    let mut next_offset: BTreeMap<u32, u32> = BTreeMap::new();
    let attributes: Vec<VertexAttribute> = layout
        .iter()
        .map(|element| {
            let offset = if element.aligned_byte_offset == u32::MAX {
                *next_offset.entry(element.input_slot).or_insert(0)
            } else {
                element.aligned_byte_offset
            };
            let format_bytes = PixelFormat::from_dxgi_code(element.format)
                .map(|format| u64::from(format.block().bytes));
            next_offset.insert(
                element.input_slot,
                offset.saturating_add(format_bytes.unwrap_or(0) as u32),
            );
            VertexAttribute::new(
                format!("{}{}", element.semantic_name, element.semantic_index),
                element.input_slot,
                u64::from(offset),
                format_bytes,
            )
        })
        .collect();
    let base: BTreeMap<u32, u64> = state
        .vertex_buffers
        .iter()
        .filter(|(_, view)| !view.resource.is_none())
        .map(|(slot, view)| (*slot, u64::from(view.stride)))
        .collect();
    let binding_sets = match command {
        Some(command @ md::Command::ExecuteIndirect { .. }) => {
            super::report::d3d12_indirect_draw_buffers(capture, frame, command, &state)
                .filter(|draws| !draws.is_empty())
                .unwrap_or_else(|| vec![base])
        }
        _ => vec![base],
    };
    let mut issues = Vec::new();
    for bindings in binding_sets {
        let buffers: Vec<VertexBuffer> = bindings
            .iter()
            .map(|(slot, stride)| VertexBuffer::new(*slot, *stride))
            .collect();
        issues.extend(vertex_input_issues(event, &inputs, &attributes, &buffers));
    }
    issues
}

pub fn pipeline_issues(capture: &Capture, frame: u32) -> Vec<PipelineIssue> {
    let commands: Vec<&md::Command> = capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands().collect())
        .unwrap_or_default();
    let mut issues = Vec::new();
    for (index, event) in super::query_frame(capture, frame).events.iter().enumerate() {
        let command = commands.get(index).copied();
        let indirect_draw = command.is_some_and(|command| {
            matches!(
                command,
                md::Command::ExecuteIndirect {
                    command_signature,
                    ..
                } if super::report::signature_issues_graphics_draw(capture, *command_signature)
            )
        });
        let rasterized =
            matches!(event.kind, EventKind::Draw | EventKind::DispatchMesh) || indirect_draw;
        let bound = rasterized
            || matches!(
                event.kind,
                EventKind::Dispatch | EventKind::DispatchGraph | EventKind::ExecuteIndirect
            );
        if !bound {
            continue;
        }
        let Ok(report) = super::draw_report(capture, frame, event.id) else {
            continue;
        };
        if rasterized {
            issues.extend(draw_state_issues(event.id, &report));
            issues.extend(vertex_issues(capture, frame, event.id, command));
        }
        issues.extend(unbound_binding_issues(event.id, &report));
    }
    dedupe_pipeline_issues(issues)
}
