use std::collections::BTreeMap;

use godray_direct3d::d3d11::Capture;
use godray_image::PixelFormat;
use godray_model::d3d11 as md;

use super::cache::Cache;
use super::report::{D3d11DrawState, apply_state_command};
use crate::EventKind;
use crate::pipeline::{
    PipelineIssue, VertexAttribute, VertexBuffer, dedupe_pipeline_issues,
    draw_state_issues_with_depth_rule, unbound_binding_issues, vertex_input_issues,
};

fn vertex_issues(
    capture: &Capture,
    event: u32,
    state: &D3d11DrawState,
    cache: &mut Cache,
) -> Vec<PipelineIssue> {
    let Some(stage) = super::report::interface_stages_cached(state, cache)
        .into_iter()
        .find(|stage| stage.stage == "vertex")
    else {
        return Vec::new();
    };
    let inputs = crate::pipeline::semantic_shader_inputs(&stage.inputs);
    if inputs.is_empty() {
        return Vec::new();
    }
    let layout_elements = state
        .input_layout
        .and_then(|layout| capture.input_layouts.get(&layout))
        .map(|layout| layout.elements.as_slice())
        .unwrap_or(&[]);
    let mut next_offset: BTreeMap<u32, u32> = BTreeMap::new();
    let attributes: Vec<VertexAttribute> = layout_elements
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
    let buffers: Vec<VertexBuffer> = state
        .vertex_buffers
        .iter()
        .filter(|(_, binding)| !binding.resource.is_none())
        .map(|(slot, binding)| VertexBuffer::new(*slot, u64::from(binding.stride)))
        .collect();
    vertex_input_issues(
        event,
        &inputs,
        &attributes,
        &buffers,
        crate::AuditSeverity::Warning,
    )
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
    let mut issues = Vec::new();
    md::walk_command_state(
        &entry.commands,
        D3d11DrawState::default(),
        |index, command, state| {
            let event_id = index as u32 + 1;
            let kind = super::report::event_kind(command);
            let draw_like = matches!(kind, EventKind::Draw | EventKind::ExecuteIndirect);
            let bound = draw_like || kind == EventKind::Dispatch;
            if bound
                && let Ok(report) = super::report::draw_report_with_state(
                    capture, frame, event_id, command, state, cache,
                )
            {
                if draw_like {
                    issues.extend(draw_state_issues_with_depth_rule(event_id, &report, false));
                    issues.extend(vertex_issues(capture, event_id, state, cache));
                }
                issues.extend(unbound_binding_issues(event_id, &report));
            }
            apply_state_command(capture, state, command, 0);
        },
    );
    dedupe_pipeline_issues(issues)
}
