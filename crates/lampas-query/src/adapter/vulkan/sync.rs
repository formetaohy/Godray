use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_frame::access::{bits, stage};
use lampas_frame::{Capture, EventKind, Frame, ResourceSpan, SyncPoint};
use lampas_image::PixelFormat;
use lampas_model::vulkan::Object;
use lampas_model::vulkan::layout::{ALL_ASPECTS, aspect_mask};

use crate::sync::{SyncDiagnostic, SyncOperation, SyncReport, flags_name};
use lampas_model::vulkan::names;

fn layout_name(layout: u32) -> String {
    names::image_layout(layout)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{layout:#x}"))
}

fn resource_metadata(capture: &Capture, resource: ObjectId) -> (Option<String>, Option<String>) {
    let kind = capture
        .objects
        .get(resource)
        .map(|entry| entry.object.kind().name().replace(' ', "-"));
    let name = capture
        .objects
        .name_of(resource)
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    (kind, name)
}

fn covers_whole_image(capture: &Capture, resource: ObjectId, span: ResourceSpan) -> bool {
    match span {
        ResourceSpan::Whole => true,
        ResourceSpan::Subresource(range) => {
            let Some(Object::Image(image)) =
                capture.objects.get(resource).map(|entry| &entry.object)
            else {
                return false;
            };
            if range.base_mip_level != 0 || range.base_array_layer != 0 {
                return false;
            }
            if range.level_count < image.mip_levels.max(1)
                || range.layer_count < image.array_layers.max(1)
            {
                return false;
            }
            let Some(format) = PixelFormat::from_vulkan_raw(image.effective_format()) else {
                return false;
            };
            let aspects = aspect_mask(format);
            let aspects = if aspects == 0 { ALL_ASPECTS } else { aspects };
            range.aspect & aspects == aspects
        }
        _ => false,
    }
}

fn operation_kind(event_kind: EventKind, point: &SyncPoint) -> &'static str {
    if point.resource.is_none() {
        return "global-barrier";
    }
    if point.ownership.is_some() {
        return "ownership";
    }
    match (point.transition.is_some(), event_kind) {
        (true, EventKind::Barrier) => "barrier",
        (true, _) => "transition",
        (false, _) => "barrier",
    }
}

const STAGES: &[(u64, &str)] = &[
    (stage::TOP_OF_PIPE, "TOP_OF_PIPE"),
    (stage::DRAW_INDIRECT, "DRAW_INDIRECT"),
    (stage::VERTEX_INPUT, "VERTEX_INPUT"),
    (stage::VERTEX_SHADER, "VERTEX_SHADER"),
    (
        stage::TESSELLATION_CONTROL_SHADER,
        "TESSELLATION_CONTROL_SHADER",
    ),
    (
        stage::TESSELLATION_EVALUATION_SHADER,
        "TESSELLATION_EVALUATION_SHADER",
    ),
    (stage::GEOMETRY_SHADER, "GEOMETRY_SHADER"),
    (stage::FRAGMENT_SHADER, "FRAGMENT_SHADER"),
    (stage::EARLY_FRAGMENT_TESTS, "EARLY_FRAGMENT_TESTS"),
    (stage::LATE_FRAGMENT_TESTS, "LATE_FRAGMENT_TESTS"),
    (stage::COLOR_ATTACHMENT_OUTPUT, "COLOR_ATTACHMENT_OUTPUT"),
    (stage::COMPUTE_SHADER, "COMPUTE_SHADER"),
    (stage::TRANSFER, "TRANSFER"),
    (stage::BOTTOM_OF_PIPE, "BOTTOM_OF_PIPE"),
    (stage::HOST, "HOST"),
    (stage::ALL_GRAPHICS, "ALL_GRAPHICS"),
    (stage::ALL_COMMANDS, "ALL_COMMANDS"),
    (stage::TASK_SHADER, "TASK_SHADER"),
    (stage::MESH_SHADER, "MESH_SHADER"),
    (stage::RAY_TRACING_SHADER, "RAY_TRACING_SHADER"),
    (
        stage::FRAGMENT_SHADING_RATE_ATTACHMENT,
        "FRAGMENT_SHADING_RATE_ATTACHMENT",
    ),
    (stage::TRANSFORM_FEEDBACK, "TRANSFORM_FEEDBACK"),
    (
        stage::ACCELERATION_STRUCTURE_BUILD,
        "ACCELERATION_STRUCTURE_BUILD",
    ),
    (
        stage::ACCELERATION_STRUCTURE_COPY,
        "ACCELERATION_STRUCTURE_COPY",
    ),
    (stage::OPTICAL_FLOW, "OPTICAL_FLOW"),
    (stage::MICROMAP_BUILD, "MICROMAP_BUILD"),
    (stage::COPY, "COPY"),
    (stage::RESOLVE, "RESOLVE"),
    (stage::BLIT, "BLIT"),
    (stage::CLEAR, "CLEAR"),
    (stage::INDEX_INPUT, "INDEX_INPUT"),
    (stage::VERTEX_ATTRIBUTE_INPUT, "VERTEX_ATTRIBUTE_INPUT"),
    (
        stage::PRE_RASTERIZATION_SHADERS,
        "PRE_RASTERIZATION_SHADERS",
    ),
    (stage::SUBPASS_SHADING, "SUBPASS_SHADING"),
    (stage::CLUSTER_CULLING, "CLUSTER_CULLING"),
    (stage::INVOCATION_MASK, "INVOCATION_MASK"),
    (stage::VIDEO_DECODE, "VIDEO_DECODE"),
    (stage::VIDEO_ENCODE, "VIDEO_ENCODE"),
];

const ACCESSES: &[(u64, &str)] = &[
    (bits::INDIRECT_COMMAND_READ, "INDIRECT_COMMAND_READ"),
    (bits::INDEX_READ, "INDEX_READ"),
    (bits::VERTEX_ATTRIBUTE_READ, "VERTEX_ATTRIBUTE_READ"),
    (bits::UNIFORM_READ, "UNIFORM_READ"),
    (bits::INPUT_ATTACHMENT_READ, "INPUT_ATTACHMENT_READ"),
    (bits::SHADER_READ, "SHADER_READ"),
    (bits::SHADER_WRITE, "SHADER_WRITE"),
    (bits::COLOR_ATTACHMENT_READ, "COLOR_ATTACHMENT_READ"),
    (bits::COLOR_ATTACHMENT_WRITE, "COLOR_ATTACHMENT_WRITE"),
    (
        bits::DEPTH_STENCIL_ATTACHMENT_READ,
        "DEPTH_STENCIL_ATTACHMENT_READ",
    ),
    (
        bits::DEPTH_STENCIL_ATTACHMENT_WRITE,
        "DEPTH_STENCIL_ATTACHMENT_WRITE",
    ),
    (bits::TRANSFER_READ, "TRANSFER_READ"),
    (bits::TRANSFER_WRITE, "TRANSFER_WRITE"),
    (bits::HOST_READ, "HOST_READ"),
    (bits::HOST_WRITE, "HOST_WRITE"),
    (bits::MEMORY_READ, "MEMORY_READ"),
    (bits::MEMORY_WRITE, "MEMORY_WRITE"),
    (
        bits::ACCELERATION_STRUCTURE_READ,
        "ACCELERATION_STRUCTURE_READ",
    ),
    (
        bits::ACCELERATION_STRUCTURE_WRITE,
        "ACCELERATION_STRUCTURE_WRITE",
    ),
    (
        bits::FRAGMENT_SHADING_RATE_ATTACHMENT_READ,
        "FRAGMENT_SHADING_RATE_ATTACHMENT_READ",
    ),
    (bits::TRANSFORM_FEEDBACK_WRITE, "TRANSFORM_FEEDBACK_WRITE"),
    (
        bits::TRANSFORM_FEEDBACK_COUNTER_READ,
        "TRANSFORM_FEEDBACK_COUNTER_READ",
    ),
    (
        bits::TRANSFORM_FEEDBACK_COUNTER_WRITE,
        "TRANSFORM_FEEDBACK_COUNTER_WRITE",
    ),
    (bits::SHADER_SAMPLED_READ, "SHADER_SAMPLED_READ"),
    (bits::SHADER_STORAGE_READ, "SHADER_STORAGE_READ"),
    (bits::SHADER_STORAGE_WRITE, "SHADER_STORAGE_WRITE"),
    (bits::SAMPLER_HEAP_READ, "SAMPLER_HEAP_READ"),
    (bits::RESOURCE_HEAP_READ, "RESOURCE_HEAP_READ"),
    (bits::INVOCATION_MASK_READ, "INVOCATION_MASK_READ"),
    (bits::SHADER_ATOMIC_WRITE, "SHADER_ATOMIC_WRITE"),
    (bits::OPTICAL_FLOW_READ, "OPTICAL_FLOW_READ"),
    (bits::OPTICAL_FLOW_WRITE, "OPTICAL_FLOW_WRITE"),
    (bits::MICROMAP_READ, "MICROMAP_READ"),
    (bits::MICROMAP_WRITE, "MICROMAP_WRITE"),
    (bits::VIDEO_DECODE_READ, "VIDEO_DECODE_READ"),
    (bits::VIDEO_DECODE_WRITE, "VIDEO_DECODE_WRITE"),
    (bits::VIDEO_ENCODE_READ, "VIDEO_ENCODE_READ"),
    (bits::VIDEO_ENCODE_WRITE, "VIDEO_ENCODE_WRITE"),
];

fn state_points(syncs: &[SyncPoint]) -> Vec<&SyncPoint> {
    let mut by_resource: BTreeMap<ObjectId, Vec<&SyncPoint>> = BTreeMap::new();
    for point in syncs {
        if point.resource.is_none() || (point.transition.is_none() && point.ownership.is_none()) {
            continue;
        }
        by_resource.entry(point.resource).or_default().push(point);
    }
    let mut ordered = Vec::new();
    for (_, points) in by_resource {
        let mut pending = points;
        while !pending.is_empty() {
            let root = pending
                .iter()
                .position(|point| {
                    point.transition.is_some_and(|transition| {
                        !pending.iter().any(|other| {
                            other
                                .transition
                                .is_some_and(|candidate| candidate.next == transition.previous)
                        })
                    })
                })
                .or_else(|| pending.iter().position(|point| point.transition.is_none()))
                .unwrap_or(0);
            ordered.push(pending.remove(root));
        }
    }
    ordered
}

pub fn sync_report(capture: &Capture, frame: &Frame) -> SyncReport {
    let mut report = SyncReport::new(frame.frame);
    let mut tracked_layouts: BTreeMap<ObjectId, u32> = BTreeMap::new();
    for event in &frame.events {
        for point in state_points(&event.syncs) {
            let resource = point.resource;
            if let Some(transition) = point.transition {
                if point.ownership.is_some() || !covers_whole_image(capture, resource, point.span) {
                    tracked_layouts.remove(&resource);
                } else {
                    if let Some(&tracked) = tracked_layouts.get(&resource)
                        && tracked != transition.previous
                    {
                        let expected = layout_name(tracked);
                        let declared = layout_name(transition.previous);
                        let (kind, name) = resource_metadata(capture, resource);
                        report.diagnostics.push(
                            SyncDiagnostic::new(
                                event.id.raw(),
                                "layout-mismatch",
                                Some(resource),
                                Some(expected.clone()),
                                Some(declared.clone()),
                                format!(
                                    "transition declares before {declared} but tracked layout is {expected}"
                                ),
                            )
                            .with_resource(kind, name),
                        );
                    }
                    tracked_layouts.insert(resource, transition.next);
                }
            } else if point.ownership.is_some() {
                tracked_layouts.remove(&resource);
            }
        }
        for point in &event.syncs {
            let mut row = SyncOperation::new(
                event.id.raw(),
                operation_kind(event.kind, point),
                event.label.clone(),
            );
            if !point.resource.is_none() {
                row.resource = Some(point.resource);
                if let Some(entry) = capture.objects.get(point.resource) {
                    row.resource_kind = Some(entry.object.kind().name().replace(' ', "-"));
                }
                if let Some(name) = capture.objects.name_of(point.resource) {
                    row.resource_name = Some(name.to_owned());
                }
            }
            row.range = Some(point.span.describe());
            if let Some(transition) = point.transition {
                row.before = Some(layout_name(transition.previous));
                row.after = Some(layout_name(transition.next));
            }
            if let Some(ownership) = point.ownership {
                row.source_family = Some(ownership.source_family);
                row.destination_family = Some(ownership.destination_family);
            }
            let masks = point.masks;
            row.source_stage = flags_name(masks.source_stage, STAGES);
            row.source_access = flags_name(masks.source_access, ACCESSES);
            row.destination_stage = flags_name(masks.destination_stage, STAGES);
            row.destination_access = flags_name(masks.destination_access, ACCESSES);
            report.operations.push(row);
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_stage_and_access_masks() {
        assert_eq!(
            flags_name(stage::VERTEX_SHADER | stage::FRAGMENT_SHADER, STAGES).as_deref(),
            Some("VERTEX_SHADER|FRAGMENT_SHADER")
        );
        assert_eq!(
            flags_name(bits::TRANSFER_READ | bits::TRANSFER_WRITE, ACCESSES).as_deref(),
            Some("TRANSFER_READ|TRANSFER_WRITE")
        );
        assert_eq!(flags_name(0, ACCESSES), None);
        assert!(layout_name(2).contains("ATTACHMENT_OPTIMAL"));
    }
}
