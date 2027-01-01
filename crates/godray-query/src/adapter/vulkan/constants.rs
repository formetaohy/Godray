use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use godray_core::ObjectId;
use godray_model::vulkan::{ContentStage, Object, PipelineStage};
use godray_shader::{Binding, BindingKind, ShaderStage};
use godray_vulkan::frame::{Capture, Event, EventKind, Frame, PushConstantRange, ResolvedBinding};

use crate::adapter::Error;
use crate::constants::{ConstantBinding, ConstantKind, Constants};

use super::reflection::entry_bindings;

pub(super) struct ActiveStage {
    pub(super) flags: u32,
    pub(super) stage: ShaderStage,
    pub(super) entry_point: String,
    pub(super) module: ObjectId,
}

fn push_stage(stage: &PipelineStage, out: &mut Vec<ActiveStage>) {
    let Some(shader_stage) = ShaderStage::from_vulkan_flag(stage.stage) else {
        return;
    };
    out.push(ActiveStage {
        flags: stage.stage,
        stage: shader_stage,
        entry_point: stage.entry_point.clone(),
        module: stage.module,
    });
}

fn push_graph_stage(stage: &PipelineStage, out: &mut Vec<ActiveStage>) {
    let shader_stage = ShaderStage::from_vulkan_flag(stage.stage).unwrap_or(ShaderStage::Compute);
    out.push(ActiveStage {
        flags: stage.stage,
        stage: shader_stage,
        entry_point: stage.entry_point.clone(),
        module: stage.module,
    });
}

fn collect_object_stages(
    capture: &Capture,
    id: ObjectId,
    out: &mut Vec<ActiveStage>,
    visiting: &mut BTreeSet<ObjectId>,
) {
    if !visiting.insert(id) {
        return;
    }
    let Some(entry) = capture.objects.get(id) else {
        return;
    };
    match &entry.object {
        Object::GraphicsPipeline(pipeline) => {
            for stage in &pipeline.stages {
                push_stage(stage, out);
            }
            for library in &pipeline.libraries {
                collect_object_stages(capture, *library, out, visiting);
            }
        }
        Object::ComputePipeline(pipeline) => push_stage(&pipeline.stage, out),
        Object::RayTracingPipeline(pipeline) => {
            for stage in &pipeline.stages {
                push_stage(stage, out);
            }
            for library in &pipeline.libraries {
                collect_object_stages(capture, *library, out, visiting);
            }
        }
        Object::ExecutionGraphPipeline(pipeline) => {
            for stage in &pipeline.stages {
                push_graph_stage(stage, out);
            }
            for library in &pipeline.libraries {
                collect_object_stages(capture, *library, out, visiting);
            }
            if let Some(base) = pipeline.base_pipeline {
                collect_object_stages(capture, base, out, visiting);
            }
        }
        Object::DataGraphPipeline(pipeline) => {
            if let godray_model::vulkan::DataGraphPipelineSource::Shader(shader) = &pipeline.source
            {
                out.push(ActiveStage {
                    flags: 0,
                    stage: ShaderStage::Compute,
                    entry_point: shader.entry_point.clone(),
                    module: shader.module,
                });
            }
        }
        _ => {}
    }
}

pub(super) fn active_stages(capture: &Capture, event: &Event) -> Vec<ActiveStage> {
    let mut stages = Vec::new();
    let Some(state) = event.state.as_ref() else {
        return stages;
    };
    let pipeline = event
        .pipeline
        .or_else(|| state.pipeline_at(event.bind_point));
    if let Some(pipeline) = pipeline {
        collect_object_stages(capture, pipeline, &mut stages, &mut BTreeSet::new());
    }
    for (flags, id) in &state.shader_objects {
        if let Some(entry) = capture.objects.get(*id)
            && let Object::ShaderObject(object) = &entry.object
        {
            let flag = if flags.count_ones() == 1 {
                *flags
            } else {
                (0..32)
                    .map(|bit| 1u32 << bit)
                    .find(|bit| flags & bit != 0 && ShaderStage::from_vulkan_flag(*bit).is_some())
                    .unwrap_or(0)
            };
            if let Some(stage) = ShaderStage::from_vulkan_flag(flag) {
                stages.push(ActiveStage {
                    flags: flag,
                    stage,
                    entry_point: object.entry_point.clone(),
                    module: *id,
                });
            }
        }
    }
    stages
}

pub(super) fn event_accesses(
    capture: &Capture,
    event: &Event,
    cache: &mut super::cache::Cache,
) -> Option<Vec<std::rc::Rc<godray_shader::access::AccessSet>>> {
    let stages = active_stages(capture, event);
    if stages.is_empty() {
        return None;
    }
    let mut accesses = Vec::with_capacity(stages.len());
    for stage in stages {
        let access = cache
            .access(capture, stage.module)
            .filter(|access| access.complete)?;
        accesses.push(access);
    }
    Some(accesses)
}

fn descriptor_matches(descriptor: &ResolvedBinding, binding: &Binding) -> bool {
    descriptor.slot == binding.group && descriptor.binding == binding.binding
}

fn buffer_size(capture: &Capture, resource: ObjectId) -> Option<u64> {
    match &capture.objects.get(resource)?.object {
        Object::Buffer(buffer) => Some(buffer.size),
        _ => None,
    }
}

fn effective_size(offset: u64, requested: u64, limit: u64) -> u64 {
    if offset >= limit || requested == 0 {
        return 0;
    }
    offset
        .saturating_add(requested)
        .min(limit)
        .saturating_sub(offset)
}

fn push_constant_bytes(
    event: &Event,
    flags: u32,
    bank: u32,
    base: u32,
    size: u32,
) -> Option<Vec<u8>> {
    let state = event.state.as_ref()?;
    push_constant_bytes_from_ranges(&state.push_constants, flags, bank, base, size)
}

fn push_constant_bytes_from_ranges(
    ranges: &[PushConstantRange],
    flags: u32,
    bank: u32,
    base: u32,
    size: u32,
) -> Option<Vec<u8>> {
    let size = usize::try_from(size).ok()?;
    if size == 0 {
        return Some(Vec::new());
    }
    let base = u64::from(base);
    let end = base.checked_add(size as u64)?;
    let mut bytes = vec![0u8; size];
    let mut covered = vec![false; size];
    for range in ranges.iter().rev() {
        if range.bank != bank || range.stages & flags == 0 {
            continue;
        }
        let start = u64::from(range.offset);
        let range_end = start.checked_add(range.data.len() as u64)?;
        if range_end <= base || start >= end {
            continue;
        }
        let copy_start = start.max(base);
        let copy_end = range_end.min(end);
        let destination = usize::try_from(copy_start - base).ok()?;
        let source = usize::try_from(copy_start - start).ok()?;
        let len = usize::try_from(copy_end - copy_start).ok()?;
        for index in 0..len {
            let slot = destination + index;
            if !covered[slot] {
                bytes[slot] = range.data[source + index];
                covered[slot] = true;
            }
        }
    }
    covered.iter().all(|value| *value).then_some(bytes)
}

fn written_before(model: &Frame, event_id: u32, buffer: ObjectId) -> bool {
    model.events.iter().any(|candidate| {
        candidate.id.raw() < event_id
            && candidate
                .all_edges()
                .any(|edge| edge.resource == buffer && edge.access.writes())
    })
}

fn written_after(model: &Frame, event_id: u32, buffer: ObjectId) -> bool {
    model.events.iter().any(|candidate| {
        candidate.id.raw() > event_id
            && candidate
                .all_edges()
                .any(|edge| edge.resource == buffer && edge.access.writes())
    })
}

pub fn constants_text(
    capture: &mut Capture,
    path: &Path,
    model: &Frame,
    frame_index: u32,
    event_id: u32,
    stage_filter: Option<ShaderStage>,
) -> Result<String, Error> {
    constants_text_with_dynamic(
        capture,
        path,
        model,
        frame_index,
        event_id,
        stage_filter,
        None,
    )
}

pub fn constants_text_with_dynamic(
    capture: &mut Capture,
    path: &Path,
    model: &Frame,
    frame_index: u32,
    event_id: u32,
    stage_filter: Option<ShaderStage>,
    dynamic: Option<&godray_shader::access_trace::DynamicAccess>,
) -> Result<String, Error> {
    let constants = constants_report_with_dynamic(
        capture,
        path,
        model,
        frame_index,
        event_id,
        stage_filter,
        dynamic,
    )?;
    Ok(crate::constants::constants_text(&constants))
}

pub fn constants_report(
    capture: &mut Capture,
    path: &Path,
    model: &Frame,
    frame_index: u32,
    event_id: u32,
    stage_filter: Option<ShaderStage>,
) -> Result<Constants, Error> {
    constants_report_with_dynamic(
        capture,
        path,
        model,
        frame_index,
        event_id,
        stage_filter,
        None,
    )
}

pub fn constants_report_with_dynamic(
    capture: &mut Capture,
    path: &Path,
    model: &Frame,
    frame_index: u32,
    event_id: u32,
    stage_filter: Option<ShaderStage>,
    dynamic: Option<&godray_shader::access_trace::DynamicAccess>,
) -> Result<Constants, Error> {
    let event = model.event(event_id).ok_or_else(|| Error::MissingEvent {
        path: path.to_path_buf(),
        event: event_id,
    })?;
    if event.kind != EventKind::Draw && event.kind != EventKind::Dispatch {
        return Err(Error::UnsupportedQuery(format!(
            "event {event_id} is a {}, not a draw or dispatch",
            event.kind.name()
        )));
    }
    let mut cache = super::cache::Cache::new();
    let descriptors = event.descriptors(capture);
    let stages = active_stages(capture, event);
    let validated = dynamic.map(|access| super::access::validated_stages(capture, event, access));
    let mut bindings = Vec::new();
    let mut constant_rows = Vec::new();
    let mut stage_access = BTreeMap::new();
    let mut ranges: BTreeMap<(ObjectId, u64, u64), Option<Vec<u8>>> = BTreeMap::new();
    let mut snapshot_stages: BTreeMap<(ObjectId, u64, u64), ContentStage> = BTreeMap::new();
    let mut replay_ranges = Vec::new();
    for stage in &stages {
        if stage_filter.is_some_and(|requested| requested != stage.stage) {
            continue;
        }
        let access = cache
            .access(capture, stage.module)
            .filter(|access| access.complete)
            .map(|access| (*access).clone());
        stage_access.insert(stage.stage.name().to_owned(), access);
        let Some(shader) = cache.reflection(capture, stage.module) else {
            bindings.push(ConstantBinding {
                stage: stage.stage.name().to_owned(),
                kind: ConstantKind::ConstantBuffer,
                set: None,
                binding: None,
                bank: None,
                node: None,
                name: String::new(),
                resource: None,
                offset: 0,
                size: 0,
                layout: None,
                bytes: None,
                issue: Some(format!(
                    "shader module {} has no SPIR-V reflection",
                    stage.module.raw()
                )),
                access: None,
            });
            continue;
        };
        for binding in entry_bindings(&shader, &stage.entry_point) {
            if binding.kind != BindingKind::UniformBuffer {
                continue;
            }
            let layout = binding.layout.clone();
            let runtime_tail = layout
                .as_ref()
                .is_some_and(godray_shader::LayoutType::has_runtime_array);
            let layout_size = layout.as_ref().map(|layout| u64::from(layout.size()));
            let matched: Vec<&ResolvedBinding> = descriptors
                .iter()
                .filter(|descriptor| descriptor_matches(descriptor, binding))
                .collect();
            if matched.is_empty() {
                constant_rows.push((bindings.len(), stage.stage, 0));
                bindings.push(ConstantBinding {
                    stage: stage.stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: Some(binding.group),
                    binding: Some(binding.binding),
                    bank: None,
                    node: None,
                    name: binding.name.clone(),
                    resource: None,
                    offset: 0,
                    size: layout_size
                        .or_else(|| binding.buffer_size.map(u64::from))
                        .unwrap_or(0),
                    layout,
                    bytes: None,
                    issue: Some("descriptor is not bound".to_owned()),
                    access: None,
                });
                continue;
            }
            for descriptor in matched {
                let name = match binding.array {
                    godray_shader::ArrayShape::Scalar => binding.name.clone(),
                    _ => format!("{}[{}]", binding.name, descriptor.array_index),
                };
                let Some(resource) = descriptor.resource else {
                    constant_rows.push((bindings.len(), stage.stage, descriptor.array_index));
                    bindings.push(ConstantBinding {
                        stage: stage.stage.name().to_owned(),
                        kind: ConstantKind::ConstantBuffer,
                        set: Some(binding.group),
                        binding: Some(binding.binding),
                        bank: None,
                        node: None,
                        name,
                        resource: None,
                        offset: descriptor.offset,
                        size: layout_size.unwrap_or(0),
                        layout: layout.clone(),
                        bytes: None,
                        issue: Some("descriptor has no buffer".to_owned()),
                        access: None,
                    });
                    continue;
                };
                let limit = buffer_size(capture, resource).unwrap_or(0);
                let requested = if runtime_tail {
                    let bound_limit = buffer_size(capture, resource)
                        .unwrap_or(0)
                        .saturating_sub(descriptor.offset);
                    descriptor
                        .size
                        .filter(|size| *size > 0)
                        .or_else(|| (bound_limit > 0).then_some(bound_limit))
                        .or_else(|| binding.buffer_size.map(u64::from))
                        .unwrap_or(0)
                        .max(layout_size.unwrap_or(0))
                } else {
                    layout_size
                        .or(descriptor.size)
                        .or_else(|| binding.buffer_size.map(u64::from))
                        .unwrap_or(0)
                };
                let effective_size = effective_size(descriptor.offset, requested, limit);
                let key = (resource, descriptor.offset, effective_size);
                if effective_size > 0
                    && let Entry::Vacant(slot) = ranges.entry(key)
                {
                    slot.insert(None);
                    let before = written_before(model, event_id, resource);
                    let after = written_after(model, event_id, resource);
                    let snapshot = if before {
                        (!after
                            && capture
                                .content_summary(frame_index, resource, ContentStage::End)
                                .is_some())
                        .then_some(ContentStage::End)
                    } else if capture
                        .content_summary(frame_index, resource, ContentStage::Start)
                        .is_some()
                    {
                        Some(ContentStage::Start)
                    } else if !after
                        && capture
                            .content_summary(frame_index, resource, ContentStage::End)
                            .is_some()
                    {
                        Some(ContentStage::End)
                    } else {
                        None
                    };
                    match snapshot {
                        Some(stage) => {
                            snapshot_stages.insert(key, stage);
                        }
                        None if before => replay_ranges.push(godray_vulkan::BufferRange {
                            buffer: resource,
                            offset: descriptor.offset,
                            size: effective_size,
                        }),
                        None => {}
                    }
                }
                constant_rows.push((bindings.len(), stage.stage, descriptor.array_index));
                bindings.push(ConstantBinding {
                    stage: stage.stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: Some(binding.group),
                    binding: Some(binding.binding),
                    bank: None,
                    node: None,
                    name,
                    resource: Some(resource),
                    offset: descriptor.offset,
                    size: requested,
                    layout: layout.clone(),
                    bytes: None,
                    issue: (effective_size < requested).then(|| {
                        format!(
                            "buffer {resource} holds {limit} bytes, shorter than the {requested} byte constant block"
                        )
                    }),
                access: None,
                });
            }
        }
        for block in &shader.push_constant_blocks {
            let name = if block.name.is_empty() {
                "pushConstant".to_owned()
            } else {
                block.name.clone()
            };
            let Some(layout) = block.layout.as_ref() else {
                bindings.push(ConstantBinding {
                    stage: stage.stage.name().to_owned(),
                    kind: ConstantKind::PushConstant,
                    set: None,
                    binding: None,
                    bank: Some(block.bank),
                    node: None,
                    name,
                    resource: None,
                    offset: u64::from(block.member_offset),
                    size: 0,
                    layout: None,
                    bytes: None,
                    issue: Some("push constant layout is unavailable".to_owned()),
                    access: None,
                });
                continue;
            };
            let size = layout.size();
            let bytes = push_constant_bytes(
                event,
                stage.flags,
                block.bank,
                block.member_offset,
                layout.extent(),
            );
            let issue = bytes.is_none().then(|| {
                if block.bank == 0 && block.member_offset == 0 {
                    "push constants are not bound for this stage".to_owned()
                } else {
                    format!(
                        "push constants are not bound for stage bank {} at offset {}",
                        block.bank, block.member_offset
                    )
                }
            });
            bindings.push(ConstantBinding {
                stage: stage.stage.name().to_owned(),
                kind: ConstantKind::PushConstant,
                set: None,
                binding: None,
                bank: Some(block.bank),
                node: None,
                name,
                resource: None,
                offset: u64::from(block.member_offset),
                size: u64::from(size),
                layout: Some(layout.clone()),
                bytes,
                issue,
                access: None,
            });
        }
    }
    crate::adapter::shader_access::annotate_constants(
        &mut bindings,
        &stage_access,
        godray_shader::access::BindingClass::ConstantBuffer,
    );
    let mut elements = Vec::new();
    if let Some(validated) = validated.as_ref() {
        for (row, stage, element) in &constant_rows {
            let Some(stage_access) = validated.iter().find(|entry| entry.stage == *stage) else {
                continue;
            };
            let binding = &mut bindings[*row];
            let (Some(set), Some(slot)) = (binding.set, binding.binding) else {
                continue;
            };
            let role = stage_access.bindings.iter().find(|entry| {
                entry.binding.class == godray_shader::access::BindingClass::ConstantBuffer
                    && entry.binding.space == set
                    && entry.binding.binding == slot
                    && entry.element == *element
            });
            binding.access = Some(
                role.map(|entry| crate::BindingAccess::from_shader(entry.access))
                    .unwrap_or(crate::BindingAccess::Unused),
            );
        }
        for stage_access in validated {
            for entry in &stage_access.bindings {
                if entry.binding.class != godray_shader::access::BindingClass::ConstantBuffer {
                    continue;
                }
                elements.push(crate::constants::ConstantElementAccess {
                    stage: stage_access.stage.name().to_owned(),
                    set: entry.binding.space,
                    binding: entry.binding.binding,
                    element: entry.element,
                    access: crate::BindingAccess::from_shader(entry.access),
                });
            }
        }
    }
    let snapshot_resources: BTreeSet<(ObjectId, ContentStage)> = snapshot_stages
        .iter()
        .map(|((resource, _, _), stage)| (*resource, *stage))
        .collect();
    let replayed = !replay_ranges.is_empty();
    capture.attach_content(path, |frame_id, resource, stage| {
        frame_id == frame_index
            && (if replayed {
                stage == ContentStage::Start || snapshot_resources.contains(&(resource, stage))
            } else {
                snapshot_resources.contains(&(resource, stage))
            })
    })?;
    if !replay_ranges.is_empty() {
        let probe = godray_vulkan::read_buffers(
            capture,
            &godray_vulkan::Options {
                compare: false,
                validate: false,
                profile: false,
                profile_counters: false,
                boundary: Some(godray_vulkan::Boundary {
                    event: event_id,
                    depth: event.depth,
                    resource: None,
                    probe: None,
                }),
                target: None,
                frame: Some(frame_index),
                variant: None,
                overrides: Default::default(),
                state: Default::default(),
                image_compare: None,
            },
            &replay_ranges,
        )?;
        for read in probe.value {
            let key = (read.buffer, read.offset, read.data.len() as u64);
            if let Some(slot) = ranges.get_mut(&key) {
                *slot = Some(read.data);
            }
        }
    }
    for (key, slot) in ranges.iter_mut() {
        if slot.is_some() {
            continue;
        }
        let (resource, offset, size) = *key;
        let stage = snapshot_stages
            .get(key)
            .copied()
            .unwrap_or(ContentStage::Start);
        let data = capture
            .resource_content(frame_index, resource)
            .and_then(|content| content.at(stage))
            .and_then(|snapshot| match &snapshot.content {
                godray_model::vulkan::Content::Buffer { data, .. } => {
                    let start = usize::try_from(offset).ok()?;
                    let end = start.checked_add(usize::try_from(size).ok()?)?;
                    data.get(start..end).map(|bytes| bytes.to_vec())
                }
                _ => None,
            });
        *slot = data;
    }
    for binding in &mut bindings {
        let (Some(resource), true) = (binding.resource, binding.bytes.is_none()) else {
            continue;
        };
        let offset = binding.offset;
        let runtime_tail = binding
            .layout
            .as_ref()
            .is_some_and(godray_shader::LayoutType::has_runtime_array);
        let size = if runtime_tail {
            binding.size
        } else {
            binding
                .layout
                .as_ref()
                .map(|layout| u64::from(layout.size()))
                .unwrap_or(binding.size)
        };
        let limit = buffer_size(capture, resource).unwrap_or(0);
        let effective = effective_size(offset, size, limit);
        if let Some(bytes) = ranges
            .get(&(resource, offset, effective))
            .and_then(Option::as_ref)
        {
            binding.bytes = Some(bytes.clone());
        } else if binding.issue.is_none() {
            binding.issue = Some("buffer content is unavailable in the capture".to_owned());
        }
    }
    Ok(Constants {
        frame: frame_index,
        event: event_id,
        bindings,
        elements,
    })
}
