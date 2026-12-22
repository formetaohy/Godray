use lampas_frame::{Capture, Event, EventKind, Frame};
use lampas_model::vulkan::Object;

use crate::adapter::shader_access::binding_class;
use crate::pipeline::{
    PipelineIssue, ShaderInput, VertexAttribute, VertexBuffer, dedupe_pipeline_issues,
    draw_state_issues, vertex_input_issues,
};
use crate::view::GeometryStageColumnView;

fn descriptor_bound(bindings: &[crate::BindingReport], set: u32, binding: u32) -> bool {
    bindings.iter().any(|entry| {
        entry.set == set
            && entry.binding == binding
            && (entry.resource.is_some() || entry.kind == "inline-uniform-block")
    })
}

fn binding_issues(
    capture: &Capture,
    event: &Event,
    event_id: u32,
    report: &crate::DrawReport,
) -> Vec<PipelineIssue> {
    let mut issues = Vec::new();
    for stage in super::constants::active_stages(capture, event) {
        let Some(reflection) = super::reflection::module_reflection(capture, stage.module) else {
            continue;
        };
        let Some(access) = super::reflection::module_access(capture, stage.module)
            .filter(|access| access.complete)
        else {
            continue;
        };
        for binding in super::reflection::entry_bindings(&reflection, &stage.entry_point) {
            let Some(class) = binding_class(binding.kind) else {
                continue;
            };
            let Some(role) = access.access(class, binding.group, binding.binding) else {
                continue;
            };
            if !role.used() || descriptor_bound(&report.bindings, binding.group, binding.binding) {
                continue;
            }
            let name = if binding.name.is_empty() {
                String::new()
            } else {
                format!(" \"{}\"", binding.name)
            };
            issues.push(PipelineIssue::new(
                event_id,
                "unbound-shader-binding",
                format!(
                    "{} stage {}{} at set {} binding {} is not bound",
                    stage.stage.name(),
                    binding.kind.name(),
                    name,
                    binding.group,
                    binding.binding
                ),
            ));
        }
    }
    issues
}

fn shader_inputs(inputs: &[GeometryStageColumnView]) -> Vec<ShaderInput> {
    inputs
        .iter()
        .filter(|column| column.builtin.is_none())
        .filter_map(|column| {
            let location = column.location?;
            Some(ShaderInput::new(
                format!("location={location}"),
                column.name.clone(),
            ))
        })
        .collect()
}

fn vertex_issues(
    capture: &Capture,
    frame: &Frame,
    event: &Event,
    event_id: u32,
) -> Vec<PipelineIssue> {
    let pipeline_id = event
        .pipeline
        .or_else(|| event.state.as_ref()?.pipeline_at(event.bind_point));
    let Some(pipeline_id) = pipeline_id else {
        return Vec::new();
    };
    let Some(entry) = capture.objects.get(pipeline_id) else {
        return Vec::new();
    };
    let Object::GraphicsPipeline(pipeline) = &entry.object else {
        return Vec::new();
    };
    if !pipeline.libraries.is_empty() || !pipeline.referenced_pipelines.is_empty() {
        return Vec::new();
    }
    let dynamic = event.state.as_ref().and_then(|state| {
        state.dynamic.iter().rev().find_map(|state| match state {
            lampas_model::vulkan::DynamicState::VertexInput {
                bindings,
                attributes,
            } => Some((bindings.as_slice(), attributes.as_slice())),
            _ => None,
        })
    });
    let (vertex_bindings, vertex_attributes) = match dynamic {
        Some((bindings, attributes)) => (bindings, attributes),
        None if pipeline.dynamic_states.contains(&1_000_352_000) => {
            return Vec::new();
        }
        None => (
            pipeline.vertex_bindings.as_slice(),
            pipeline.vertex_attributes.as_slice(),
        ),
    };
    let Some(stage) = super::stageio::interface_stages(capture, frame, event_id)
        .into_iter()
        .find(|stage| stage.stage == "vertex")
    else {
        return Vec::new();
    };
    let inputs = shader_inputs(&stage.inputs);
    if inputs.is_empty() {
        return Vec::new();
    }
    let attributes: Vec<VertexAttribute> = vertex_attributes
        .iter()
        .map(|attribute| {
            VertexAttribute::new(
                format!("location={}", attribute.location),
                attribute.binding,
                u64::from(attribute.offset),
                lampas_image::PixelFormat::from_vulkan_raw(attribute.format)
                    .map(|format| u64::from(format.block().bytes)),
            )
        })
        .collect();
    let buffers: Vec<VertexBuffer> = event
        .state
        .as_ref()
        .map(|state| {
            state
                .vertex_buffers
                .iter()
                .filter(|binding| !binding.buffer.is_none())
                .map(|binding| {
                    let stride = binding.stride.or_else(|| {
                        vertex_bindings
                            .iter()
                            .find(|candidate| candidate.binding == binding.binding)
                            .map(|candidate| u64::from(candidate.stride))
                    });
                    VertexBuffer::new(binding.binding, stride.unwrap_or(0))
                })
                .collect()
        })
        .unwrap_or_default();
    vertex_input_issues(event_id, &inputs, &attributes, &buffers)
}

pub fn pipeline_issues(capture: &Capture, frame: &Frame) -> Vec<PipelineIssue> {
    let mut issues = Vec::new();
    for event in &frame.events {
        if !matches!(event.kind, EventKind::Draw | EventKind::Dispatch) {
            continue;
        }
        let event_id = event.id.raw();
        let Some(report) = super::report::draw_report(capture, frame, event_id) else {
            continue;
        };
        if event.kind == EventKind::Draw {
            issues.extend(draw_state_issues(event_id, &report));
            issues.extend(vertex_issues(capture, frame, event, event_id));
        }
        issues.extend(binding_issues(capture, event, event_id, &report));
    }
    dedupe_pipeline_issues(issues)
}
