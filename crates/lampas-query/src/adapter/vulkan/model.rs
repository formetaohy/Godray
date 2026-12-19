use std::collections::BTreeMap;

use crate::{
    Access, DrawParameters, Event, EventKind as QueryEventKind, Frame as QueryFrame, PixelInfo,
    ResourceAccess, ResourceInfo,
};
use lampas_core::ObjectId;
use lampas_frame::{Capture, DrawCall, EventKind, Frame, ResourceAccess as FrameAccess};
use lampas_image::PixelFormat;
use lampas_model::vulkan::Object;

fn event_kind(kind: EventKind) -> QueryEventKind {
    match kind {
        EventKind::Queue => QueryEventKind::Other,
        EventKind::Marker | EventKind::Label | EventKind::Snapshot => QueryEventKind::Marker,
        EventKind::Pass | EventKind::Subpass => QueryEventKind::RenderPass,
        EventKind::Draw => QueryEventKind::Draw,
        EventKind::Dispatch => QueryEventKind::Dispatch,
        EventKind::Copy | EventKind::HostImage => QueryEventKind::Copy,
        EventKind::Clear => QueryEventKind::Clear,
        EventKind::Barrier | EventKind::SparseBind | EventKind::Bind => QueryEventKind::Barrier,
        EventKind::Query => QueryEventKind::Query,
        EventKind::Event | EventKind::Condition => QueryEventKind::Other,
        EventKind::Execute => QueryEventKind::Execute,
        EventKind::Acquire => QueryEventKind::State,
        EventKind::Present => QueryEventKind::Present,
        EventKind::HostWrite => QueryEventKind::WriteImmediate,
        EventKind::Video => QueryEventKind::Other,
    }
}

fn access(access: FrameAccess) -> Access {
    match access {
        FrameAccess::Read => Access::Read,
        FrameAccess::Write => Access::Write,
        FrameAccess::ReadWrite => Access::ReadWrite,
    }
}

fn combine(left: Access, right: Access) -> Access {
    let left_read = matches!(left, Access::Read | Access::ReadWrite);
    let right_read = matches!(right, Access::Read | Access::ReadWrite);
    let left_write = matches!(left, Access::Write | Access::ReadWrite);
    let right_write = matches!(right, Access::Write | Access::ReadWrite);
    match (left_read || right_read, left_write || right_write) {
        (true, true) => Access::ReadWrite,
        (true, false) => Access::Read,
        (false, true) => Access::Write,
        (false, false) => Access::State,
    }
}

fn push_access(accesses: &mut Vec<ResourceAccess>, resource: ObjectId, value: Access) {
    if let Some(existing) = accesses
        .iter_mut()
        .find(|candidate| candidate.resource == resource)
    {
        existing.access = combine(existing.access, value);
    } else {
        accesses.push(ResourceAccess {
            resource,
            access: value,
        });
    }
}

fn draw_parameters(call: &DrawCall) -> Option<DrawParameters> {
    match call {
        DrawCall::Vertices {
            vertex_count,
            instance_count,
            first_vertex,
            first_instance,
        } => Some(DrawParameters::direct(
            *vertex_count,
            0,
            *instance_count,
            *first_vertex,
            0,
            0,
            *first_instance,
        )),
        DrawCall::Indexed {
            index_count,
            instance_count,
            first_index,
            vertex_offset,
            first_instance,
        } => Some(DrawParameters::direct(
            0,
            *index_count,
            *instance_count,
            0,
            *first_index,
            *vertex_offset,
            *first_instance,
        )),
        _ => None,
    }
}

pub fn query_frame_with_access(
    capture: &Capture,
    frame: &Frame,
    traces: &BTreeMap<u32, lampas_shader::access_trace::DynamicAccess>,
) -> QueryFrame {
    let mut result = query_frame(capture, frame);
    let frame_events: BTreeMap<u32, &lampas_frame::Event> = frame
        .events
        .iter()
        .map(|event| (event.id.raw(), event))
        .collect();
    for event in &mut result.events {
        let Some(dynamic) = traces.get(&event.id) else {
            continue;
        };
        let Some(frame_event) = frame_events.get(&event.id).copied() else {
            continue;
        };
        let mapped = super::access::map_event_access(capture, frame_event, dynamic);
        if mapped.stage_bits == 0 {
            continue;
        }
        let mut accesses = Vec::new();
        for edge in &frame_event.edges {
            let shader_bits = edge.detail.stage & super::access::SHADER_STAGE_MASK;
            let fixed_bits = edge.detail.stage & !super::access::SHADER_STAGE_MASK;
            if fixed_bits == 0 && shader_bits != 0 && shader_bits & !mapped.stage_bits == 0 {
                continue;
            }
            push_access(&mut accesses, edge.resource, access(edge.access));
        }
        for (resource, detail) in mapped.resources {
            push_access(&mut accesses, resource, detail.access);
            event.dynamic.push(detail);
        }
        for point in &frame_event.syncs {
            if !accesses
                .iter()
                .any(|candidate| candidate.resource == point.resource)
            {
                push_access(&mut accesses, point.resource, Access::State);
            }
        }
        event.accesses = accesses;
    }
    result
}

pub fn query_frame(capture: &Capture, frame: &Frame) -> QueryFrame {
    let mut result = QueryFrame {
        frame: frame.frame,
        events: Vec::new(),
        resources: BTreeMap::new(),
        presented: capture.presented_image(frame.frame),
    };
    for entry in capture.objects.iter() {
        let pixel = match &entry.object {
            Object::Image(image) => {
                PixelFormat::from_vulkan_raw(image.effective_format()).map(|format| PixelInfo {
                    format,
                    format_name: format.name().to_owned(),
                    extent: image.extent,
                    mip_levels: image.mip_levels,
                    layers: image.array_layers,
                    samples: image.samples,
                })
            }
            _ => None,
        };
        let unreadable_format = match &entry.object {
            Object::Image(image) if pixel.is_none() => {
                Some(format!("0x{:x}", image.effective_format()))
            }
            _ => None,
        };
        result.resources.insert(
            entry.id,
            ResourceInfo {
                id: entry.id,
                kind: entry.object.kind().name().replace(' ', "_"),
                name: entry.name.clone(),
                pixel,
                unreadable_format,
            },
        );
    }
    for event in &frame.events {
        let mut accesses = Vec::new();
        for edge in &event.edges {
            push_access(&mut accesses, edge.resource, access(edge.access));
        }
        for point in &event.syncs {
            if !accesses
                .iter()
                .any(|candidate| candidate.resource == point.resource)
            {
                push_access(&mut accesses, point.resource, Access::State);
            }
        }
        let mut query_event =
            Event::new(event.id.raw(), event_kind(event.kind), event.label.clone())
                .with_accesses(accesses)
                .with_pipeline(event.pipeline)
                .with_execution(event.depth, event.queue, event.submission);
        if let Some(draw) = event.draw.as_ref().and_then(draw_parameters) {
            query_event = query_event.with_draw(draw);
        }
        result.events.push(query_event);
    }
    result
}

#[cfg(test)]
mod tests {
    use lampas_core::GraphicsApi;
    use lampas_frame::{Capture, Frame};

    use super::query_frame;

    #[test]
    fn neutral_frame_reports_vulkan_object_kinds_and_presented_image() {
        let capture = Capture::blank(GraphicsApi::Vulkan);
        let frame = Frame::build(&capture, 0).unwrap();
        let query = query_frame(&capture, &frame);
        assert_eq!(query.frame, 0);
        assert!(query.events.is_empty());
        assert!(query.resources.is_empty());
        assert_eq!(query.presented, None);
    }
}
