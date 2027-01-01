use std::collections::BTreeSet;

use godray_core::ObjectId;
use godray_model::vulkan::mapping::{MappingSource, ShaderMapping};
use godray_model::vulkan::{Object, PipelineStage};
use godray_shader::{ArrayShape, BindingKind, HeapKind};
use godray_vulkan::frame::{Capture, DrawCall, Event, EventKind, Frame};

use crate::adapter::shader_access::binding_class;
use crate::pipeline::{
    PipelineIssue, ShaderInput, VertexAttribute, VertexBuffer, dedupe_pipeline_issues,
    draw_state_issues_with_depth_rule, vertex_input_issues,
};
use crate::view::GeometryStageColumnView;

fn binding_label(binding: &godray_shader::Binding, element: Option<u32>) -> String {
    let name = if binding.name.is_empty() {
        String::new()
    } else {
        format!(" \"{}\"", binding.name)
    };
    match element {
        Some(element) => format!("{}{name}[{element}]", binding.kind.name()),
        None => format!("{}{name}", binding.kind.name()),
    }
}

fn stage_matches(stage: &PipelineStage, active: &super::constants::ActiveStage) -> bool {
    stage.module == active.module
        && (stage.stage & active.flags != 0 || stage.entry_point == active.entry_point)
}

fn collect_mappings(
    capture: &Capture,
    id: ObjectId,
    active: &super::constants::ActiveStage,
    visited: &mut BTreeSet<ObjectId>,
    out: &mut Vec<ShaderMapping>,
) {
    if !visited.insert(id) {
        return;
    }
    let Some(entry) = capture.objects.get(id) else {
        return;
    };
    match &entry.object {
        Object::ShaderObject(object) if id == active.module => {
            out.extend(object.mappings.iter().cloned());
        }
        Object::GraphicsPipeline(pipeline) => {
            for stage in &pipeline.stages {
                if stage_matches(stage, active) {
                    out.extend(stage.mappings.iter().cloned());
                }
            }
            for library in &pipeline.libraries {
                collect_mappings(capture, *library, active, visited, out);
            }
        }
        Object::ComputePipeline(pipeline) => {
            if pipeline.stage.module == active.module {
                out.extend(pipeline.stage.mappings.iter().cloned());
            }
        }
        Object::RayTracingPipeline(pipeline) => {
            for stage in &pipeline.stages {
                if stage_matches(stage, active) {
                    out.extend(stage.mappings.iter().cloned());
                }
            }
            for library in &pipeline.libraries {
                collect_mappings(capture, *library, active, visited, out);
            }
        }
        Object::ExecutionGraphPipeline(pipeline) => {
            for stage in &pipeline.stages {
                if stage_matches(stage, active) {
                    out.extend(stage.mappings.iter().cloned());
                }
            }
            for library in &pipeline.libraries {
                collect_mappings(capture, *library, active, visited, out);
            }
            if let Some(base) = pipeline.base_pipeline {
                collect_mappings(capture, base, active, visited, out);
            }
        }
        Object::ShaderObject(object)
            if object.entry_point == active.entry_point && object.stage & active.flags != 0 =>
        {
            out.extend(object.mappings.iter().cloned());
        }
        _ => {}
    }
}

fn stage_mappings(
    capture: &Capture,
    event: &Event,
    active: &super::constants::ActiveStage,
) -> Vec<ShaderMapping> {
    let mut mappings = Vec::new();
    if let Some(entry) = capture.objects.get(active.module)
        && let Object::ShaderObject(object) = &entry.object
    {
        mappings.extend(object.mappings.iter().cloned());
    }
    let pipeline = event
        .pipeline
        .or_else(|| event.state.as_ref()?.pipeline_at(event.bind_point));
    if let Some(pipeline) = pipeline {
        collect_mappings(
            capture,
            pipeline,
            active,
            &mut BTreeSet::new(),
            &mut mappings,
        );
    }
    mappings
}

fn mapping_covers(mapping: &ShaderMapping, set: u32, binding: u32) -> bool {
    if mapping.descriptor_set != set || binding < mapping.first_binding {
        return false;
    }
    binding - mapping.first_binding < mapping.binding_count
}

fn push_data_covers(event: &Event, bank: u32, offset: u32, size: u32) -> bool {
    let Some(state) = event.state.as_ref() else {
        return false;
    };
    let size = size.max(1);
    if size > 0 && state.heap.read_bytes(bank, offset, size).is_some() {
        return true;
    }
    state.heap.push_data.iter().any(|range| {
        range.bank == bank
            && u64::from(offset) >= u64::from(range.offset)
            && u64::from(offset) + u64::from(size)
                <= u64::from(range.offset) + range.data.len() as u64
    })
}

fn mapping_available(
    event: &Event,
    mapping: &ShaderMapping,
    kind: BindingKind,
    size: Option<u32>,
) -> bool {
    let Some(state) = event.state.as_ref() else {
        return false;
    };
    let sampler = matches!(kind, BindingKind::Sampler { .. });
    let needs_resource = !sampler;
    let heap_ok = || {
        (!needs_resource || state.heap.resource_heap.is_some())
            && (!sampler || state.heap.sampler_heap.is_some())
    };
    match &mapping.source {
        MappingSource::ConstantOffset { .. } => heap_ok(),
        MappingSource::PushIndex { push_offset, .. } => {
            heap_ok() && push_data_covers(event, mapping.push_bank, *push_offset, 4)
        }
        MappingSource::IndirectIndex { push_offset, .. }
        | MappingSource::IndirectAddress { push_offset, .. } => {
            heap_ok() && push_data_covers(event, mapping.push_bank, *push_offset, 8)
        }
        MappingSource::IndirectIndexArray { push_offset, .. }
        | MappingSource::ResourceHeapData { push_offset, .. } => {
            heap_ok() && push_data_covers(event, mapping.push_bank, *push_offset, 4)
        }
        MappingSource::PushData { offset } => {
            push_data_covers(event, mapping.push_bank, *offset, size.unwrap_or(4))
        }
        MappingSource::PushAddress { offset } => {
            push_data_covers(event, mapping.push_bank, *offset, 8)
        }
        MappingSource::ShaderRecordIndex { .. }
        | MappingSource::ShaderRecordData { .. }
        | MappingSource::ShaderRecordAddress { .. } => true,
    }
}

fn heap_issues(
    event: &Event,
    event_id: u32,
    stage_name: &str,
    reflection: &godray_shader::Reflection,
    entry_point: &str,
    access: &godray_shader::access::AccessSet,
    issues: &mut Vec<PipelineIssue>,
) {
    let index = reflection
        .entry_points
        .iter()
        .position(|entry| entry.name == entry_point)
        .or_else(|| (reflection.entry_points.len() == 1).then_some(0));
    let Some(bindings) = index.and_then(|index| reflection.heap_bindings_of(index)) else {
        return;
    };
    let resource = bindings
        .iter()
        .any(|binding| binding.heap == HeapKind::Resource)
        && access
            .heap_access(HeapKind::Resource, None)
            .is_some_and(godray_shader::access::BindingAccess::used);
    let sampler = bindings
        .iter()
        .any(|binding| binding.heap == HeapKind::Sampler)
        && access
            .heap_access(HeapKind::Sampler, None)
            .is_some_and(godray_shader::access::BindingAccess::used);
    let Some(state) = event.state.as_ref() else {
        return;
    };
    if resource && state.heap.resource_heap.is_none() {
        issues.push(PipelineIssue::new(
            event_id,
            "unbound-shader-heap",
            format!("{stage_name} stage resource heap is not bound"),
        ));
    }
    if sampler && state.heap.sampler_heap.is_none() {
        issues.push(PipelineIssue::new(
            event_id,
            "unbound-shader-heap",
            format!("{stage_name} stage sampler heap is not bound"),
        ));
    }
}

fn descriptor_layout<'a>(
    capture: &'a Capture,
    event: &Event,
    set: u32,
) -> Option<&'a godray_model::vulkan::DescriptorSetLayout> {
    let state = event.state.as_ref()?;
    let slot = state
        .slots_at(event.bind_point)
        .iter()
        .find(|slot| slot.slot == set)?;
    let layout_id = match slot.source {
        godray_vulkan::frame::graph::DescriptorSource::Set(id) => {
            match capture.objects.get(id).map(|entry| &entry.object) {
                Some(Object::DescriptorSet(object)) => object.layout,
                _ => return None,
            }
        }
        godray_vulkan::frame::graph::DescriptorSource::Buffer { layout, .. }
        | godray_vulkan::frame::graph::DescriptorSource::EmbeddedSamplers(layout) => layout,
    };
    match capture.objects.get(layout_id).map(|entry| &entry.object) {
        Some(Object::DescriptorSetLayout(layout)) => Some(layout),
        _ => None,
    }
}

fn image_format_name(raw: u32) -> &'static str {
    match raw {
        1 => "Rgba32f",
        2 => "Rgba16f",
        3 => "R32f",
        4 => "Rgba8",
        5 => "Rgba8Snorm",
        6 => "Rg32f",
        7 => "Rg16f",
        8 => "R11fG11fB10f",
        9 => "R16f",
        10 => "Rgba16",
        11 => "Rgb10A2",
        12 => "Rg16",
        13 => "Rg8",
        14 => "R16",
        15 => "R8",
        16 => "Rgba16Snorm",
        17 => "Rg16Snorm",
        18 => "Rg8Snorm",
        19 => "R16Snorm",
        20 => "R8Snorm",
        21 => "Rgba32i",
        22 => "Rgba16i",
        23 => "Rgba8i",
        24 => "R32i",
        25 => "Rg32i",
        26 => "Rg16i",
        27 => "Rg8i",
        28 => "R16i",
        29 => "R8i",
        30 => "Rgba32ui",
        31 => "Rgba16ui",
        32 => "Rgba8ui",
        33 => "R32ui",
        34 => "Rgb10a2ui",
        35 => "Rg32ui",
        36 => "Rg16ui",
        37 => "Rg8ui",
        38 => "R16ui",
        39 => "R8ui",
        40 => "R64ui",
        41 => "R64i",
        _ => "Unknown",
    }
}

fn expected_image_format(raw: u32) -> Option<(u32, u8, godray_image::NumericClass)> {
    use godray_image::NumericClass::{Float, Sint, Uint};
    Some(match raw {
        1 => (4, 32, Float),
        2 => (4, 16, Float),
        3 => (1, 32, Float),
        4 | 5 => (4, 8, Float),
        6 => (2, 32, Float),
        7 => (2, 16, Float),
        9 => (1, 16, Float),
        10 | 16 => (4, 16, Float),
        12 | 17 => (2, 16, Float),
        13 | 18 => (2, 8, Float),
        14 | 19 => (1, 16, Float),
        15 | 20 => (1, 8, Float),
        21 => (4, 32, Sint),
        22 => (4, 16, Sint),
        23 => (4, 8, Sint),
        24 => (1, 32, Sint),
        25 => (2, 32, Sint),
        26 => (2, 16, Sint),
        27 => (2, 8, Sint),
        28 => (1, 16, Sint),
        29 => (1, 8, Sint),
        30 => (4, 32, Uint),
        31 => (4, 16, Uint),
        32 => (4, 8, Uint),
        33 => (1, 32, Uint),
        35 => (2, 32, Uint),
        36 => (2, 16, Uint),
        37 => (2, 8, Uint),
        38 => (1, 16, Uint),
        39 => (1, 8, Uint),
        40 => (1, 64, Uint),
        41 => (1, 64, Sint),
        _ => return None,
    })
}

fn binding_issues(
    capture: &Capture,
    frame: &Frame,
    event: &Event,
    event_id: u32,
    cache: &mut super::cache::Cache,
) -> Vec<PipelineIssue> {
    let mut issues = Vec::new();
    let Some(descriptors) = cache.descriptors(capture, frame, event_id) else {
        return Vec::new();
    };
    let bound = |set: u32, binding: u32, element: u32| {
        descriptors.iter().any(|descriptor| {
            descriptor.slot == set
                && descriptor.binding == binding
                && descriptor.array_index == element
                && descriptor.bound
        })
    };
    let bound_any = |set: u32, binding: u32| {
        descriptors.iter().any(|descriptor| {
            descriptor.slot == set && descriptor.binding == binding && descriptor.bound
        })
    };
    let report = |binding: &godray_shader::Binding,
                  element: Option<u32>,
                  stage: &str,
                  issues: &mut Vec<PipelineIssue>| {
        let index = element
            .map(|element| format!("[{element}]"))
            .unwrap_or_default();
        issues.push(PipelineIssue::new(
            event_id,
            "unbound-shader-binding",
            format!(
                "{stage} stage {} at set {} binding {}{index} is not bound",
                binding_label(binding, element),
                binding.group,
                binding.binding
            ),
        ));
    };
    let check_format = |binding: &godray_shader::Binding,
                        element: u32,
                        stage: &str,
                        issues: &mut Vec<PipelineIssue>| {
        let Some(raw) = binding
            .image_format
            .filter(|_| matches!(binding.kind, BindingKind::StorageImage { .. }))
        else {
            return;
        };
        let Some(expected) = expected_image_format(raw) else {
            return;
        };
        let Some(descriptor) = descriptors.iter().find(|descriptor| {
            descriptor.slot == binding.group
                && descriptor.binding == binding.binding
                && descriptor.array_index == element
                && descriptor.bound
        }) else {
            return;
        };
        let Some(format) = descriptor
            .view
            .and_then(|id| capture.objects.get(id))
            .and_then(|entry| match &entry.object {
                Object::ImageView(view) => Some(view.format),
                _ => None,
            })
            .or_else(|| {
                descriptor
                    .resource
                    .and_then(|id| capture.objects.get(id))
                    .and_then(|entry| match &entry.object {
                        Object::Image(image) => Some(image.effective_format()),
                        _ => None,
                    })
            })
        else {
            return;
        };
        let Some(pixel) = godray_image::PixelFormat::from_vulkan_raw(format) else {
            return;
        };
        let Some(actual) = pixel.storage_components() else {
            return;
        };
        if actual != expected {
            let index = match binding.array {
                ArrayShape::Scalar => String::new(),
                _ => format!("[{element}]"),
            };
            issues.push(PipelineIssue::new(
                event_id,
                "storage-image-format",
                format!(
                    "{stage} stage storage image at set {} binding {}{index} uses shader format {} but the bound view format is {}",
                    binding.group,
                    binding.binding,
                    image_format_name(raw),
                    pixel.bare_name()
                ),
            ));
        }
    };
    for stage in super::constants::active_stages(capture, event) {
        let Some(reflection) = cache.reflection(capture, stage.module) else {
            continue;
        };
        let Some(access) = cache
            .access(capture, stage.module)
            .filter(|access| access.complete)
        else {
            continue;
        };
        heap_issues(
            event,
            event_id,
            stage.stage.name(),
            &reflection,
            &stage.entry_point,
            &access,
            &mut issues,
        );
        let mappings = stage_mappings(capture, event, &stage);
        let mapped = |binding: &godray_shader::Binding, set: u32, index: u32| {
            mappings.iter().any(|mapping| {
                mapping_covers(mapping, set, index)
                    && mapping_available(event, mapping, binding.kind, binding.buffer_size)
            })
        };
        for binding in super::reflection::entry_bindings(&reflection, &stage.entry_point) {
            let Some(class) = binding_class(binding.kind) else {
                continue;
            };
            let Some(elements) = access.element_accesses(class, binding.group, binding.binding)
            else {
                continue;
            };
            if !elements.used() {
                continue;
            }
            let descriptor_binding =
                descriptor_layout(capture, event, binding.group).and_then(|layout| {
                    layout
                        .bindings
                        .iter()
                        .find(|candidate| candidate.binding == binding.binding)
                });
            let immutable =
                descriptor_binding.is_some_and(|entry| !entry.immutable_samplers.is_empty());
            if immutable {
                continue;
            }
            let partially_bound = descriptor_binding.is_some_and(|entry| entry.flags & 0x4 != 0);
            match binding.array {
                ArrayShape::Scalar => {
                    if elements.access(0).used() {
                        check_format(binding, 0, stage.stage.name(), &mut issues);
                        if !bound(binding.group, binding.binding, 0)
                            && !mapped(binding, binding.group, binding.binding)
                        {
                            report(binding, None, stage.stage.name(), &mut issues);
                        }
                    }
                }
                ArrayShape::Fixed(length) => {
                    let dynamic = elements.reads_all || elements.writes_all;
                    if !(partially_bound && dynamic) {
                        for element in 0..length {
                            if elements.access(element).used() {
                                check_format(binding, element, stage.stage.name(), &mut issues);
                                if !bound(binding.group, binding.binding, element)
                                    && !mapped(binding, binding.group, binding.binding)
                                {
                                    report(binding, Some(element), stage.stage.name(), &mut issues);
                                }
                            }
                        }
                    }
                }
                ArrayShape::Runtime => {
                    if elements.reads_all || elements.writes_all {
                        if !bound_any(binding.group, binding.binding)
                            && !mapped(binding, binding.group, binding.binding)
                        {
                            report(binding, None, stage.stage.name(), &mut issues);
                        }
                    } else {
                        let indices: std::collections::BTreeSet<u32> = elements
                            .reads
                            .iter()
                            .chain(elements.writes.iter())
                            .copied()
                            .collect();
                        for element in indices {
                            if elements.access(element).used() {
                                check_format(binding, element, stage.stage.name(), &mut issues);
                                if !bound(binding.group, binding.binding, element)
                                    && !mapped(binding, binding.group, binding.binding)
                                {
                                    report(binding, Some(element), stage.stage.name(), &mut issues);
                                }
                            }
                        }
                    }
                }
            }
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

fn pipeline_attributes(
    pipeline: Option<&godray_model::vulkan::GraphicsPipeline>,
    dynamic: Option<(
        &[godray_model::vulkan::VertexBinding],
        &[godray_model::vulkan::VertexAttribute],
    )>,
) -> Vec<godray_model::vulkan::VertexAttribute> {
    match (dynamic, pipeline) {
        (Some((_, attributes)), _) => attributes.to_vec(),
        (None, Some(pipeline)) => pipeline.vertex_attributes.clone(),
        (None, None) => Vec::new(),
    }
}

fn generated_vertex_issues(
    capture: &Capture,
    frame: &Frame,
    event: &Event,
    event_id: u32,
    pipeline: Option<&godray_model::vulkan::GraphicsPipeline>,
    inputs: &[ShaderInput],
    dynamic: Option<(
        &[godray_model::vulkan::VertexBinding],
        &[godray_model::vulkan::VertexAttribute],
    )>,
) -> Option<Vec<PipelineIssue>> {
    let state = event.state.as_ref()?;
    let DrawCall::Generated { invocation, .. } = event.draw.as_ref()? else {
        return None;
    };
    let mut contents = std::collections::BTreeMap::new();
    let load = |buffer| {
        capture
            .resource_content(frame.frame, buffer)
            .and_then(|content| {
                content
                    .at(godray_model::ContentStage::Start)
                    .or_else(|| content.preferred())
            })
            .and_then(|snapshot| match &snapshot.content {
                godray_model::vulkan::Content::Buffer { data, .. } => Some(data.clone()),
                _ => None,
            })
    };
    for buffer in invocation.primary_buffers() {
        let data = load(buffer)?;
        contents.insert(buffer, data);
    }
    let referenced = invocation.referenced_buffers(capture, &contents).ok()?;
    for buffer in referenced {
        if contents.contains_key(&buffer) {
            continue;
        }
        let data = load(buffer)?;
        contents.insert(buffer, data);
    }
    let draws = invocation.decode(capture, &contents).ok()?;
    let mut issues = Vec::new();
    for draw in &draws {
        let selected = draw
            .pipeline
            .and_then(|id| capture.objects.get(id))
            .and_then(|entry| match &entry.object {
                Object::GraphicsPipeline(pipeline) => Some(pipeline.as_ref()),
                _ => None,
            })
            .or(pipeline);
        let generated_attributes = if draw.pipeline.is_some() && draw.pipeline != event.pipeline {
            selected.map(|pipeline| pipeline.vertex_attributes.clone())
        } else {
            None
        };
        let attributes = match generated_attributes {
            Some(attributes) => attributes,
            None => pipeline_attributes(selected, dynamic),
        };
        let vertex_attributes: Vec<VertexAttribute> = attributes
            .iter()
            .map(|attribute| {
                VertexAttribute::new(
                    format!("location={}", attribute.location),
                    attribute.binding,
                    u64::from(attribute.offset),
                    godray_image::PixelFormat::from_vulkan_raw(attribute.format)
                        .map(|format| u64::from(format.block().bytes)),
                )
            })
            .collect();
        let pipeline_bindings = selected.map(|pipeline| pipeline.vertex_bindings.as_slice());
        let mut buffers: Vec<VertexBuffer> = state
            .vertex_buffers
            .iter()
            .filter(|binding| !binding.buffer.is_none())
            .filter_map(|binding| {
                let stride = binding.stride.or_else(|| {
                    pipeline_bindings.and_then(|bindings| {
                        bindings
                            .iter()
                            .find(|candidate| candidate.binding == binding.binding)
                            .map(|candidate| u64::from(candidate.stride))
                    })
                });
                stride.map(|stride| VertexBuffer::new(binding.binding, stride))
            })
            .collect();
        for (binding, generated) in &draw.bindings {
            if generated.buffer.is_none() {
                continue;
            }
            let stride = generated
                .stride
                .or_else(|| {
                    buffers
                        .iter()
                        .find(|candidate| candidate.binding == *binding)
                        .map(|candidate| candidate.stride)
                })
                .or_else(|| {
                    pipeline_bindings.and_then(|bindings| {
                        bindings
                            .iter()
                            .find(|candidate| candidate.binding == *binding)
                            .map(|candidate| u64::from(candidate.stride))
                    })
                })
                .unwrap_or(0);
            buffers.retain(|candidate| candidate.binding != *binding);
            buffers.push(VertexBuffer::new(*binding, stride));
        }
        issues.extend(vertex_input_issues(
            event_id,
            inputs,
            &vertex_attributes,
            &buffers,
            crate::AuditSeverity::Error,
        ));
    }
    Some(issues)
}

fn vertex_issues(
    capture: &Capture,
    frame: &Frame,
    event: &Event,
    event_id: u32,
    cache: &mut super::cache::Cache,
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
            godray_model::vulkan::DynamicState::VertexInput {
                bindings,
                attributes,
            } => Some((bindings.as_slice(), attributes.as_slice())),
            _ => None,
        })
    });
    if dynamic.is_none() && pipeline.dynamic_states.contains(&1_000_352_000) {
        return Vec::new();
    }
    let Some(stage) = super::stageio::interface_stages_cached(cache, capture, frame, event_id)
        .into_iter()
        .find(|stage| stage.stage == "vertex")
    else {
        return Vec::new();
    };
    let inputs = shader_inputs(&stage.inputs);
    if inputs.is_empty() {
        return Vec::new();
    }
    if let Some(generated) = generated_vertex_issues(
        capture,
        frame,
        event,
        event_id,
        Some(pipeline),
        &inputs,
        dynamic,
    ) {
        return generated;
    }
    let vertex_attributes = pipeline_attributes(Some(pipeline), dynamic);
    let attributes: Vec<VertexAttribute> = vertex_attributes
        .iter()
        .map(|attribute| {
            VertexAttribute::new(
                format!("location={}", attribute.location),
                attribute.binding,
                u64::from(attribute.offset),
                godray_image::PixelFormat::from_vulkan_raw(attribute.format)
                    .map(|format| u64::from(format.block().bytes)),
            )
        })
        .collect();
    let vertex_bindings = match dynamic {
        Some((bindings, _)) => bindings,
        None => pipeline.vertex_bindings.as_slice(),
    };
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
    vertex_input_issues(
        event_id,
        &inputs,
        &attributes,
        &buffers,
        crate::AuditSeverity::Error,
    )
}

pub fn pipeline_issues(capture: &Capture, frame: &Frame) -> Vec<PipelineIssue> {
    let mut cache = super::cache::Cache::new();
    pipeline_issues_cached(capture, frame, &mut cache)
}

pub fn pipeline_issues_cached(
    capture: &Capture,
    frame: &Frame,
    cache: &mut super::cache::Cache,
) -> Vec<PipelineIssue> {
    let mut issues = Vec::new();
    for event in &frame.events {
        if !matches!(event.kind, EventKind::Draw | EventKind::Dispatch) {
            continue;
        }
        let event_id = event.id.raw();
        let Some(report) = super::report::draw_report_cached(capture, frame, event_id, cache)
        else {
            continue;
        };
        if event.kind == EventKind::Draw {
            issues.extend(draw_state_issues_with_depth_rule(event_id, &report, false));
            issues.extend(vertex_issues(capture, frame, event, event_id, cache));
        }
        issues.extend(binding_issues(capture, frame, event, event_id, cache));
    }
    dedupe_pipeline_issues(issues)
}
