use std::collections::{BTreeMap, BTreeSet};

use godray_core::ObjectId;
use godray_model::vulkan::Object;
use godray_shader::access_trace::{DynamicAccess, StageAccess};
use godray_vulkan::frame::{Capture, Event as FrameEvent};

use crate::{
    Access, AccessRange, BindingAccess as ReportBindingAccess, ElementAccess, ResourceDynamicAccess,
};

pub(super) const SHADER_STAGE_MASK: u64 = godray_vulkan::frame::access::stage::VERTEX_SHADER
    | godray_vulkan::frame::access::stage::TESSELLATION_CONTROL_SHADER
    | godray_vulkan::frame::access::stage::TESSELLATION_EVALUATION_SHADER
    | godray_vulkan::frame::access::stage::GEOMETRY_SHADER
    | godray_vulkan::frame::access::stage::FRAGMENT_SHADER
    | godray_vulkan::frame::access::stage::COMPUTE_SHADER
    | godray_vulkan::frame::access::stage::TASK_SHADER
    | godray_vulkan::frame::access::stage::MESH_SHADER
    | godray_vulkan::frame::access::stage::RAY_TRACING_SHADER
    | godray_vulkan::frame::access::stage::SUBPASS_SHADING
    | godray_vulkan::frame::access::stage::CLUSTER_CULLING
    | godray_vulkan::frame::access::stage::INVOCATION_MASK;

struct AtomicPipelines {
    modules: BTreeMap<ObjectId, bool>,
    pipelines: BTreeMap<ObjectId, bool>,
}

impl AtomicPipelines {
    fn new() -> Self {
        Self {
            modules: BTreeMap::new(),
            pipelines: BTreeMap::new(),
        }
    }

    fn uses_atomics(&mut self, capture: &Capture, pipeline: ObjectId) -> bool {
        *self.pipelines.entry(pipeline).or_insert_with(|| {
            let Some(entry) = capture.objects.get(pipeline) else {
                return false;
            };
            let modules: Vec<ObjectId> = match &entry.object {
                Object::GraphicsPipeline(pipeline) => {
                    pipeline.stages.iter().map(|stage| stage.module).collect()
                }
                Object::ComputePipeline(pipeline) => vec![pipeline.stage.module],
                Object::RayTracingPipeline(pipeline) => {
                    pipeline.stages.iter().map(|stage| stage.module).collect()
                }
                _ => return false,
            };
            modules.into_iter().any(|module| {
                *self.modules.entry(module).or_insert_with(|| {
                    match capture.objects.get(module).map(|entry| &entry.object) {
                        Some(Object::Shader(shader)) => godray_shader::access::spirv(&shader.code)
                            .is_some_and(|access| access.atomics),
                        _ => false,
                    }
                })
            })
        })
    }
}

pub fn atomic_written_resources(
    capture: &Capture,
    frame: &godray_vulkan::frame::Frame,
    candidates: &BTreeSet<ObjectId>,
) -> BTreeSet<ObjectId> {
    let mut result = BTreeSet::new();
    if candidates.is_empty() {
        return result;
    }
    let mut pipelines = AtomicPipelines::new();
    for event in &frame.events {
        let Some(pipeline) = event.pipeline else {
            continue;
        };
        if !event
            .all_edges()
            .any(|edge| edge.access.writes() && candidates.contains(&edge.resource))
        {
            continue;
        }
        if !pipelines.uses_atomics(capture, pipeline) {
            continue;
        }
        for edge in event.all_edges() {
            if edge.access.writes() && candidates.contains(&edge.resource) {
                result.insert(edge.resource);
            }
        }
    }
    result
}

pub fn atomic_derived_resources(
    capture: &Capture,
    frame: &godray_vulkan::frame::Frame,
) -> BTreeSet<ObjectId> {
    let mut pipelines = AtomicPipelines::new();
    let mut tainted = BTreeSet::new();
    let mut tainted_events = vec![false; frame.events.len()];
    for (index, event) in frame.events.iter().enumerate() {
        let mut atomic = event
            .pipeline
            .is_some_and(|pipeline| pipelines.uses_atomics(capture, pipeline));
        if !atomic {
            atomic = event
                .all_edges()
                .any(|edge| edge.access.reads() && tainted.contains(&edge.resource));
        }
        if !atomic {
            atomic = event
                .parent
                .is_some_and(|parent| parent < index && tainted_events[parent]);
        }
        if !atomic {
            continue;
        }
        let mut cursor = Some(index);
        while let Some(current) = cursor {
            let ancestor = &frame.events[current];
            tainted_events[current] = true;
            for edge in ancestor.all_edges() {
                if edge.access.writes() {
                    tainted.insert(edge.resource);
                }
            }
            for target in &ancestor.targets {
                if !target.is_none() {
                    tainted.insert(*target);
                }
            }
            if let Some(depth_target) = ancestor.depth_target
                && !depth_target.is_none()
            {
                tainted.insert(depth_target);
            }
            for attachment in &ancestor.attachments {
                if !attachment.image.is_none() {
                    tainted.insert(attachment.image);
                }
                if let Some(resolve) = attachment.resolve
                    && !resolve.is_none()
                {
                    tainted.insert(resolve);
                }
            }
            cursor = ancestor.parent;
        }
    }
    tainted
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
            let access = existing.access.merge(incoming.access);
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
        .map(|stage| godray_vulkan::frame::access::shader_stage_bits(stage.stage.vulkan_flag()))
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
            let Some(access) = Access::from_read_write(entry.access.read, entry.access.write)
            else {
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
                record.access = record.access.merge(access);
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
            let Some(access) = Access::from_read_write(entry.access.read, entry.access.write)
            else {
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
            record.access = record.access.merge(access);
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
    let result = godray_vulkan::access::probe(
        capture,
        frame,
        event,
        false,
        godray_vulkan::access::DEFAULT_CAPACITY,
    )?;
    Ok(result.value.access)
}

pub fn probe_frame(
    capture: &Capture,
    frame: u32,
    model: &godray_vulkan::frame::Frame,
) -> Result<BTreeMap<u32, DynamicAccess>, crate::adapter::Error> {
    Ok(godray_vulkan::access::probe_frame(
        capture,
        frame,
        model,
        false,
        godray_vulkan::access::DEFAULT_CAPACITY,
    )?)
}

pub fn probe_events(
    capture: &Capture,
    frame: u32,
    model: &godray_vulkan::frame::Frame,
    events: &[u32],
) -> Result<BTreeMap<u32, DynamicAccess>, crate::adapter::Error> {
    Ok(godray_vulkan::access::probe_frame_events(
        capture,
        frame,
        model,
        events,
        false,
        godray_vulkan::access::DEFAULT_CAPACITY,
    )?)
}
