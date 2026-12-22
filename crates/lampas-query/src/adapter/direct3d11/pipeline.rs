use std::collections::BTreeMap;

use lampas_direct3d::d3d11::Capture;
use lampas_image::PixelFormat;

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

fn vertex_issues(capture: &Capture, frame: u32, event: u32) -> Vec<PipelineIssue> {
    let Ok((state, _)) = super::report::d3d11_state(capture, frame, event) else {
        return Vec::new();
    };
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
    vertex_input_issues(event, &inputs, &attributes, &buffers)
}

pub fn pipeline_issues(capture: &Capture, frame: u32) -> Vec<PipelineIssue> {
    let mut issues = Vec::new();
    for event in &super::query_frame(capture, frame).events {
        let draw_like = matches!(event.kind, EventKind::Draw | EventKind::ExecuteIndirect);
        if !draw_like && event.kind != EventKind::Dispatch {
            continue;
        }
        let Ok(report) = super::draw_report(capture, frame, event.id) else {
            continue;
        };
        if draw_like {
            issues.extend(draw_state_issues(event.id, &report));
            issues.extend(vertex_issues(capture, frame, event.id));
        }
        issues.extend(unbound_binding_issues(event.id, &report));
    }
    dedupe_pipeline_issues(issues)
}
