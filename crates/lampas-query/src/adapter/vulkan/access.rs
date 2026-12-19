use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_frame::{Capture, Event as FrameEvent};
use lampas_model::vulkan::Object;
use lampas_shader::access::BindingAccess;
use lampas_shader::access_trace::{DynamicAccess, StageAccess};

use crate::{
    Access, AccessRange, BindingAccess as ReportBindingAccess, ElementAccess, ResourceDynamicAccess,
};

pub(super) const SHADER_STAGE_MASK: u64 = lampas_frame::access::stage::VERTEX_SHADER
    | lampas_frame::access::stage::TESSELLATION_CONTROL_SHADER
    | lampas_frame::access::stage::TESSELLATION_EVALUATION_SHADER
    | lampas_frame::access::stage::GEOMETRY_SHADER
    | lampas_frame::access::stage::FRAGMENT_SHADER
    | lampas_frame::access::stage::COMPUTE_SHADER
    | lampas_frame::access::stage::TASK_SHADER
    | lampas_frame::access::stage::MESH_SHADER
    | lampas_frame::access::stage::RAY_TRACING_SHADER
    | lampas_frame::access::stage::SUBPASS_SHADING
    | lampas_frame::access::stage::CLUSTER_CULLING
    | lampas_frame::access::stage::INVOCATION_MASK;

fn role_access(role: BindingAccess) -> Option<Access> {
    match (role.read, role.write) {
        (true, true) => Some(Access::ReadWrite),
        (true, false) => Some(Access::Read),
        (false, true) => Some(Access::Write),
        (false, false) => None,
    }
}

fn combine_access(existing: Access, incoming: Access) -> Access {
    let read = matches!(existing, Access::Read | Access::ReadWrite)
        || matches!(incoming, Access::Read | Access::ReadWrite);
    let write = matches!(existing, Access::Write | Access::ReadWrite)
        || matches!(incoming, Access::Write | Access::ReadWrite);
    match (read, write) {
        (true, true) => Access::ReadWrite,
        (true, false) => Access::Read,
        (false, true) => Access::Write,
        (false, false) => Access::State,
    }
}

fn merge_access(existing: Option<Access>, incoming: Access) -> Access {
    existing.map_or(incoming, |existing| combine_access(existing, incoming))
}

pub(crate) fn validated_stages<'a>(
    capture: &Capture,
    event: &FrameEvent,
    access: &'a DynamicAccess,
) -> Vec<&'a StageAccess> {
    let active = super::constants::active_stages(capture, event);
    let mut validated = Vec::new();
    for stage in &access.stages {
        if !stage.complete() {
            continue;
        }
        let Some(active_stage) = active.iter().find(|entry| entry.stage == stage.stage) else {
            continue;
        };
        let Some(static_access) = super::reflection::module_access(capture, active_stage.module)
            .filter(|access| access.complete)
        else {
            continue;
        };
        let mut consistent = true;
        for entry in &stage.bindings {
            let Some(role) = static_access.access(
                entry.binding.class,
                entry.binding.space,
                entry.binding.binding,
            ) else {
                consistent = false;
                break;
            };
            if (entry.access.read && !role.read) || (entry.access.write && !role.write) {
                consistent = false;
                break;
            }
        }
        if consistent {
            validated.push(stage);
        }
    }
    validated
}

fn buffer_at_address(capture: &Capture, address: u64) -> Option<(ObjectId, u64, u64)> {
    let mut found = None;
    for (&buffer, &base) in &capture.buffer_addresses {
        let Some(entry) = capture.objects.get(buffer) else {
            continue;
        };
        let Object::Buffer(record) = &entry.object else {
            continue;
        };
        if address >= base && address < base.saturating_add(record.size) {
            if found.is_some() {
                return None;
            }
            found = Some((buffer, address - base, record.size));
        }
    }
    found
}

fn merge_ranges(ranges: &mut Vec<AccessRange>, mut incoming: AccessRange) {
    let mut merged = Vec::new();
    for existing in ranges.drain(..) {
        let existing_end = if existing.size == 0 {
            u64::MAX
        } else {
            existing.offset.saturating_add(existing.size)
        };
        let incoming_end = if incoming.size == 0 {
            u64::MAX
        } else {
            incoming.offset.saturating_add(incoming.size)
        };
        if existing.offset < incoming_end && incoming.offset < existing_end {
            let start = existing.offset.min(incoming.offset);
            let end = existing_end.max(incoming_end);
            let access = combine_access(existing.access, incoming.access);
            incoming = AccessRange {
                offset: start,
                size: if end == u64::MAX {
                    0
                } else {
                    end.saturating_sub(start)
                },
                access,
            };
        } else {
            merged.push(existing);
        }
    }
    merged.push(incoming);
    merged.sort_by_key(|range| (range.offset, range.size));
    *ranges = merged;
}

pub(crate) struct MappedEventAccess {
    pub stage_bits: u64,
    pub resources: BTreeMap<ObjectId, ResourceDynamicAccess>,
}

pub(crate) fn map_event_access(
    capture: &Capture,
    event: &FrameEvent,
    dynamic: &DynamicAccess,
) -> MappedEventAccess {
    let stages = validated_stages(capture, event, dynamic);
    let stage_bits = stages
        .iter()
        .map(|stage| lampas_frame::access::shader_stage_bits(stage.stage.vulkan_flag()))
        .fold(0u64, |left, right| left | right);
    let mut mapped: BTreeMap<ObjectId, ResourceDynamicAccess> = BTreeMap::new();
    if stages.is_empty() {
        return MappedEventAccess {
            stage_bits,
            resources: mapped,
        };
    }
    let descriptors = event.descriptors(capture);
    for stage in stages {
        for entry in &stage.bindings {
            let Some(access) = role_access(entry.access) else {
                continue;
            };
            let matching: Vec<_> = descriptors
                .iter()
                .filter(|descriptor| {
                    descriptor.slot == entry.binding.space
                        && descriptor.binding == entry.binding.binding
                        && descriptor.array_index == entry.element
                })
                .collect();
            for descriptor in matching {
                let Some(resource) = descriptor.resource.filter(|id| !id.is_none()) else {
                    continue;
                };
                let record = mapped
                    .entry(resource)
                    .or_insert_with(|| ResourceDynamicAccess {
                        resource,
                        access,
                        elements: Vec::new(),
                        ranges: Vec::new(),
                    });
                record.access = merge_access(Some(record.access), access);
                let element = ElementAccess {
                    stage: stage.stage.name(),
                    set: entry.binding.space,
                    binding: entry.binding.binding,
                    element: entry.element,
                    access: ReportBindingAccess::from_shader(entry.access),
                };
                if !record.elements.contains(&element) {
                    record.elements.push(element);
                }
            }
        }
        for entry in &stage.addresses {
            let Some(access) = role_access(entry.access) else {
                continue;
            };
            let Some((resource, offset, size)) = buffer_at_address(capture, entry.address) else {
                continue;
            };
            let available = size.saturating_sub(offset);
            let length = match entry.size {
                0 => available,
                requested => requested.min(available),
            };
            let record = mapped
                .entry(resource)
                .or_insert_with(|| ResourceDynamicAccess {
                    resource,
                    access,
                    elements: Vec::new(),
                    ranges: Vec::new(),
                });
            record.access = merge_access(Some(record.access), access);
            merge_ranges(
                &mut record.ranges,
                AccessRange {
                    offset,
                    size: length,
                    access,
                },
            );
        }
    }
    for record in mapped.values_mut() {
        record.elements.sort();
        record.elements.dedup();
        record
            .ranges
            .sort_by_key(|range| (range.offset, range.size));
    }
    MappedEventAccess {
        stage_bits,
        resources: mapped,
    }
}

pub fn probe_event(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Result<DynamicAccess, crate::adapter::Error> {
    let result = lampas_replay::access::probe(
        capture,
        frame,
        event,
        false,
        lampas_replay::access::DEFAULT_CAPACITY,
    )?;
    Ok(result.value.access)
}

pub fn probe_frame(
    capture: &Capture,
    frame: u32,
    model: &lampas_frame::Frame,
) -> Result<BTreeMap<u32, DynamicAccess>, crate::adapter::Error> {
    let mut traces = BTreeMap::new();
    for event in &model.events {
        if !matches!(
            event.kind,
            lampas_frame::EventKind::Draw | lampas_frame::EventKind::Dispatch
        ) {
            continue;
        }
        let event_id = event.id.raw();
        traces.insert(event_id, probe_event(capture, frame, event_id)?);
    }
    Ok(traces)
}
