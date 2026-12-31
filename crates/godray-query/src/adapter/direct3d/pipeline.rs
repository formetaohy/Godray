use std::collections::BTreeMap;

use godray_direct3d::file::Capture;
use godray_image::PixelFormat;
use godray_model::direct3d as md;

use super::cache::Cache;
use super::state::D3d12State;
use crate::EventKind;
use crate::pipeline::{
    PipelineIssue, VertexAttribute, VertexBuffer, dedupe_pipeline_issues,
    draw_state_issues_with_depth_rule, unbound_binding_issues, vertex_input_issues,
};

fn vertex_layout(
    capture: &Capture,
    state: &D3d12State,
    cache: &mut Cache,
) -> Option<Vec<md::InputElement>> {
    if let Some(pipeline) = state.pipeline {
        return capture
            .pipelines
            .get(&pipeline)
            .and_then(md::PipelineDesc::graphics)
            .map(|graphics| graphics.input_layout.to_vec());
    }
    super::stateobject::resolve_generic_program_cached(capture, state, cache)
        .ok()
        .flatten()
        .map(|program| program.input_layout.clone())
}

fn vertex_issues(
    capture: &Capture,
    frame: u32,
    event: u32,
    command: &md::Command,
    state: &D3d12State,
    cache: &mut Cache,
) -> Vec<PipelineIssue> {
    let views = super::report::stage_views_for_state(capture, state, cache);
    let Some(stage) = views.iter().find(|stage| stage.stage == "vertex") else {
        return Vec::new();
    };
    let inputs = crate::pipeline::semantic_shader_inputs(&stage.inputs);
    if inputs.is_empty() {
        return Vec::new();
    }
    let Some(layout) = vertex_layout(capture, state, cache) else {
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
        md::Command::ExecuteIndirect { .. } => {
            super::report::d3d12_indirect_draw_buffers(capture, frame, command, state)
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
        issues.extend(vertex_input_issues(
            event,
            &inputs,
            &attributes,
            &buffers,
            crate::AuditSeverity::Warning,
        ));
    }
    issues
}

pub fn pipeline_issues(capture: &Capture, frame: u32) -> Vec<PipelineIssue> {
    let mut cache = Cache::new(capture);
    pipeline_issues_cached(capture, frame, &mut cache)
}

pub fn pipeline_issues_cached(
    capture: &Capture,
    frame: u32,
    cache: &mut Cache,
) -> Vec<PipelineIssue> {
    let Some(entry) = capture.frames.get(&frame) else {
        return Vec::new();
    };
    let mut state = D3d12State::new(capture, frame);
    let owners: Vec<u64> = entry
        .command_owners()
        .map(|(_, sequence)| sequence)
        .collect();
    let mut issues = Vec::new();
    for (index, command) in entry.commands().enumerate() {
        if index == 0 || owners.get(index) != owners.get(index - 1) {
            state.reset_command_list();
        }
        let event_id = index as u32 + 1;
        let kind = super::report::event_kind(command);
        let indirect_draw = matches!(
            command,
            md::Command::ExecuteIndirect {
                command_signature,
                ..
            } if super::report::signature_issues_graphics_draw(capture, *command_signature)
        );
        let rasterized = matches!(kind, EventKind::Draw | EventKind::DispatchMesh) || indirect_draw;
        let bound = rasterized
            || matches!(
                kind,
                EventKind::Dispatch | EventKind::DispatchGraph | EventKind::ExecuteIndirect
            );
        if bound
            && let Ok(report) = super::report::draw_report_with_state(
                capture, frame, event_id, command, &state, cache,
            )
        {
            if rasterized {
                issues.extend(draw_state_issues_with_depth_rule(event_id, &report, false));
                issues.extend(vertex_issues(
                    capture, frame, event_id, command, &state, cache,
                ));
            }
            issues.extend(unbound_binding_issues(event_id, &report));
        }
        state.apply(command);
    }
    dedupe_pipeline_issues(issues)
}
