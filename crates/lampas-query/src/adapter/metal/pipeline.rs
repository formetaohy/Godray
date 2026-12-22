use lampas_metal::file::Capture;
use lampas_model::metal as md;

use crate::EventKind;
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
    frame: u32,
    event: u32,
    report: &crate::DrawReport,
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
    let mut issues = Vec::new();
    for event in &super::query_frame(capture, frame).events {
        if event.kind != EventKind::Draw {
            continue;
        }
        let Ok(report) = super::draw_report(capture, frame, event.id) else {
            continue;
        };
        issues.extend(draw_state_issues(event.id, &report));
        issues.extend(vertex_issues(capture, frame, event.id, &report));
    }
    dedupe_pipeline_issues(issues)
}
