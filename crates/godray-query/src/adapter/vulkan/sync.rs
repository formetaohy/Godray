use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_image::PixelFormat;
use godray_model::vulkan::Object;
use godray_model::vulkan::layout::{ALL_ASPECTS, aspect_mask};
use godray_vulkan::frame::access::{bits, stage};
use godray_vulkan::frame::graph::DeviceEvent;
use godray_vulkan::frame::{Capture, EventKind, Frame, FrameOp, ResourceSpan, SyncPoint};

use crate::sync::{SyncDiagnostic, SyncOperation, SyncReport, flags_name};
use godray_model::vulkan::names;

fn layout_name(layout: u32) -> String {
    names::image_layout(layout)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{layout:#x}"))
}

const UNDEFINED_LAYOUT: u32 = 0;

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
                || range.layer_count < image.layout_layers().max(1)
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

const DEPENDENCY_FLAGS: &[(u64, &str)] = &[
    (0x1, "BY_REGION"),
    (0x2, "VIEW_LOCAL"),
    (0x4, "DEVICE_GROUP"),
    (0x8, "FEEDBACK_LOOP"),
    (0x20, "QUEUE_FAMILY_OWNERSHIP_TRANSFER_USE_ALL_STAGES"),
    (0x40, "ASYMMETRIC_EVENT"),
];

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

#[derive(Default)]
struct EventStatus {
    signaled: bool,
    pending: Option<PendingEventSplit>,
}

struct PendingEventSplit {
    event_id: u32,
    queue: Option<u32>,
}

fn event_operation(
    capture: &Capture,
    event_id: u32,
    kind: &'static str,
    target: ObjectId,
    command: &str,
) -> SyncOperation {
    let mut row = SyncOperation::new(event_id, kind, command.to_owned());
    row.resource = Some(target);
    row.resource_kind = Some("event".to_owned());
    if let Some(name) = capture
        .objects
        .name_of(target)
        .filter(|name| !name.is_empty())
    {
        row.resource_name = Some(name.to_owned());
    }
    row
}

fn push_event_diagnostic(
    capture: &Capture,
    report: &mut SyncReport,
    event: u32,
    kind: &'static str,
    target: ObjectId,
    expected: Option<String>,
    declared: Option<String>,
    message: impl Into<String>,
) {
    let (resource_kind, resource_name) = resource_metadata(capture, target);
    report.diagnostics.push(
        SyncDiagnostic::new(event, kind, Some(target), expected, declared, message)
            .with_resource(resource_kind, resource_name),
    );
}

fn track_sync_layouts(
    capture: &Capture,
    event_id: u32,
    syncs: &[SyncPoint],
    tracked_layouts: &mut BTreeMap<ObjectId, u32>,
    report: &mut SyncReport,
) {
    for point in state_points(syncs) {
        let resource = point.resource;
        if let Some(transition) = point.transition {
            if point.ownership.is_some() || !covers_whole_image(capture, resource, point.span) {
                tracked_layouts.remove(&resource);
            } else {
                if let Some(&tracked) = tracked_layouts.get(&resource)
                    && transition.previous != UNDEFINED_LAYOUT
                    && tracked != transition.previous
                {
                    let expected = layout_name(tracked);
                    let declared = layout_name(transition.previous);
                    let (kind, name) = resource_metadata(capture, resource);
                    report.diagnostics.push(
                        SyncDiagnostic::new(
                            event_id,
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
}

fn push_sync_operations(
    capture: &Capture,
    event_id: u32,
    event_kind: EventKind,
    event_label: &str,
    syncs: &[SyncPoint],
    report: &mut SyncReport,
) {
    for point in syncs {
        let mut row = SyncOperation::new(
            event_id,
            operation_kind(event_kind, point),
            event_label.to_owned(),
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
        row.source_access_3 = flags_name(masks.source_access_3, &[]);
        row.destination_stage = flags_name(masks.destination_stage, STAGES);
        row.destination_access = flags_name(masks.destination_access, ACCESSES);
        row.destination_access_3 = flags_name(masks.destination_access_3, &[]);
        row.flags = flags_name(u64::from(point.dependency_flags), DEPENDENCY_FLAGS);
        report.operations.push(row);
    }
}

pub fn sync_report(capture: &Capture, frame: &Frame) -> SyncReport {
    let mut report = SyncReport::new(frame.frame);
    let mut tracked_layouts: BTreeMap<ObjectId, u32> = BTreeMap::new();
    let mut event_status: BTreeMap<ObjectId, EventStatus> = BTreeMap::new();
    for op in capture.frame_ops_for(frame.frame) {
        if let FrameOp::EventStates(states) = op
            && states.frame_index == frame.frame
        {
            for (event, signaled) in &states.states {
                event_status.insert(
                    *event,
                    EventStatus {
                        signaled: *signaled,
                        pending: None,
                    },
                );
            }
        }
    }
    let boundaries = godray_vulkan::frame::close_boundaries(&frame.events);
    for (index, event) in frame.events.iter().enumerate() {
        if let Some(closing) = boundaries.get(&index) {
            for &closing_index in closing {
                let closing = &frame.events[closing_index];
                track_sync_layouts(
                    capture,
                    closing.id.raw(),
                    &closing.close_syncs,
                    &mut tracked_layouts,
                    &mut report,
                );
                push_sync_operations(
                    capture,
                    closing.id.raw(),
                    closing.kind,
                    &closing.label,
                    &closing.close_syncs,
                    &mut report,
                );
            }
        }
        track_sync_layouts(
            capture,
            event.id.raw(),
            &event.syncs,
            &mut tracked_layouts,
            &mut report,
        );
        if let Some(device_event) = &event.device_event {
            match device_event {
                DeviceEvent::Set {
                    event: target,
                    stage,
                } => {
                    let status = event_status.entry(*target).or_default();
                    status.signaled = true;
                    status.pending = Some(PendingEventSplit {
                        event_id: event.id.raw(),
                        queue: Some(event.queue),
                    });
                    let mut row = event_operation(
                        capture,
                        event.id.raw(),
                        "event-set",
                        *target,
                        &event.label,
                    );
                    row.source_stage = flags_name(*stage, STAGES);
                    report.operations.push(row);
                }
                DeviceEvent::Reset {
                    event: target,
                    stage,
                } => {
                    let status = event_status.entry(*target).or_default();
                    status.signaled = false;
                    status.pending = None;
                    let mut row = event_operation(
                        capture,
                        event.id.raw(),
                        "event-reset",
                        *target,
                        &event.label,
                    );
                    row.source_stage = flags_name(*stage, STAGES);
                    report.operations.push(row);
                }
                DeviceEvent::Wait { events: targets } => {
                    let mut row =
                        SyncOperation::new(event.id.raw(), "event-wait", event.label.clone());
                    row.detail = Some(format!(
                        "events={}",
                        targets
                            .iter()
                            .map(|target| target.raw().to_string())
                            .collect::<Vec<_>>()
                            .join(",")
                    ));
                    report.operations.push(row);
                    for target in targets {
                        let status = event_status.entry(*target).or_default();
                        if !status.signaled {
                            push_event_diagnostic(
                                capture,
                                &mut report,
                                event.id.raw(),
                                "event-unsignaled",
                                *target,
                                Some("signaled".to_owned()),
                                Some("unsignaled".to_owned()),
                                format!(
                                    "WaitEvents waits for event #{} which is not signaled",
                                    target.raw()
                                ),
                            );
                            continue;
                        }
                        if let Some(pending) = status.pending.take()
                            && let Some(begin) = pending.queue
                            && begin != event.queue
                        {
                            push_event_diagnostic(
                                capture,
                                &mut report,
                                event.id.raw(),
                                "split-queue-mismatch",
                                *target,
                                Some(format!("queue={begin}")),
                                Some(format!("queue={}", event.queue)),
                                format!(
                                    "event #{} was set on queue {begin} at event {} but waited on queue {} at event {}",
                                    target.raw(),
                                    pending.event_id,
                                    event.queue,
                                    event.id.raw()
                                ),
                            );
                        }
                    }
                }
                DeviceEvent::HostSet { event: target } => {
                    let status = event_status.entry(*target).or_default();
                    status.signaled = true;
                    status.pending = Some(PendingEventSplit {
                        event_id: event.id.raw(),
                        queue: None,
                    });
                    report.operations.push(event_operation(
                        capture,
                        event.id.raw(),
                        "event-host-set",
                        *target,
                        &event.label,
                    ));
                }
                DeviceEvent::HostReset { event: target } => {
                    let status = event_status.entry(*target).or_default();
                    status.signaled = false;
                    status.pending = None;
                    report.operations.push(event_operation(
                        capture,
                        event.id.raw(),
                        "event-host-reset",
                        *target,
                        &event.label,
                    ));
                }
                DeviceEvent::HostWait { event: target } => {
                    let status = event_status.entry(*target).or_default();
                    status.pending = None;
                    report.operations.push(event_operation(
                        capture,
                        event.id.raw(),
                        "event-host-wait",
                        *target,
                        &event.label,
                    ));
                }
            }
        }
        push_sync_operations(
            capture,
            event.id.raw(),
            event.kind,
            &event.label,
            &event.syncs,
            &mut report,
        );
    }
    if let Some(closing) = boundaries.get(&frame.events.len()) {
        for &closing_index in closing {
            let closing = &frame.events[closing_index];
            track_sync_layouts(
                capture,
                closing.id.raw(),
                &closing.close_syncs,
                &mut tracked_layouts,
                &mut report,
            );
            push_sync_operations(
                capture,
                closing.id.raw(),
                closing.kind,
                &closing.label,
                &closing.close_syncs,
                &mut report,
            );
        }
    }
    let mut unclosed: Vec<(u32, ObjectId, u32)> = event_status
        .iter()
        .filter_map(|(target, status)| {
            status
                .pending
                .as_ref()
                .map(|pending| (pending.event_id, *target, pending.event_id))
        })
        .collect();
    unclosed.sort_unstable_by_key(|(event, target, _)| (*event, *target));
    for (event, target, begin_event) in unclosed {
        push_event_diagnostic(
            capture,
            &mut report,
            event,
            "split-unclosed",
            target,
            Some("waited".to_owned()),
            Some("pending".to_owned()),
            format!(
                "event #{} set at event {begin_event} was never waited on or reset within the frame",
                target.raw()
            ),
        );
    }
    report
}
