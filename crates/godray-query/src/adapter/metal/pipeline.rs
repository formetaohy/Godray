use godray_metal::file::Capture;
use godray_model::metal as md;

use super::cache::Cache;
use super::report::MetalState;
use crate::pipeline::{
    PipelineIssue, ShaderInput, VertexAttribute, VertexBuffer, dedupe_pipeline_issues,
    draw_state_issues, vertex_input_issues,
};
use crate::view::GeometryStageColumnView;

fn shader_inputs(inputs: &[GeometryStageColumnView]) -> Vec<ShaderInput> {
    inputs
        .iter()
        .filter(|column| column.builtin.is_none())
        .filter_map(|column| {
            let location = column.location?;
            Some(ShaderInput::new(
                format!("attribute={location}"),
                column.name.clone(),
            ))
        })
        .collect()
}

fn vertex_issues(
    capture: &Capture,
    state: &MetalState,
    event: u32,
    report: &crate::DrawReport,
    cache: &mut Cache,
) -> Vec<PipelineIssue> {
    let Some(stage) = super::report::interface_stages_cached(capture, state, cache)
        .into_iter()
        .find(|stage| stage.stage == "vertex")
    else {
        return Vec::new();
    };
    let inputs = shader_inputs(&stage.inputs);
    if inputs.is_empty() {
        return Vec::new();
    }
    let Some(pipeline_id) = report.pipeline else {
        return Vec::new();
    };
    let Some(md::RenderPipelineDesc::Vertex(pipeline)) = capture.render_pipelines.get(&pipeline_id)
    else {
        return Vec::new();
    };
    let attributes: Vec<VertexAttribute> = pipeline
        .vertex_descriptor
        .iter()
        .flat_map(|descriptor| descriptor.attributes.iter().enumerate())
        .filter_map(|(location, attribute)| {
            let attribute = attribute.as_ref()?;
            Some(VertexAttribute::new(
                format!("attribute={location}"),
                attribute.buffer_index,
                attribute.offset,
                super::report::mtl_vertex_format(attribute.format)
                    .map(|format| u64::from(format.block().bytes)),
            ))
        })
        .collect();
    let buffers: Vec<VertexBuffer> = report
        .vertex_buffers
        .iter()
        .map(|binding| VertexBuffer::new(binding.binding, binding.stride))
        .collect();
    vertex_input_issues(event, &inputs, &attributes, &buffers)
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
    let mut state = MetalState::new();
    let mut issues = Vec::new();
    for (index, command) in entry.commands.iter().enumerate() {
        state.apply(capture, command);
        if super::report::event_kind(command) != crate::EventKind::Draw {
            continue;
        }
        let event_id = index as u32 + 1;
        let Ok(report) =
            super::report::draw_report_with_state(capture, frame, event_id, command, &state)
        else {
            continue;
        };
        issues.extend(draw_state_issues(event_id, &report));
        issues.extend(vertex_issues(capture, &state, event_id, &report, cache));
    }
    dedupe_pipeline_issues(issues)
}
