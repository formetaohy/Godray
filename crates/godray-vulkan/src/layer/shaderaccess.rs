use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock, RwLock};

use godray_core::ObjectId;
use godray_model::vulkan::{
    DescriptorBindingContent, DescriptorContent, DescriptorKind, MappingSource, Object,
    PipelineStage, SHADER_CODE_TYPE_SPIRV, ShaderMapping,
};
use godray_shader::BindingKind;
use godray_shader::reflect::Reflection;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct WritableBinding {
    pub group: u32,
    pub binding: u32,
    pub image: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum HeapWriteKind {
    Buffer,
    Image,
}

impl HeapWriteKind {
    pub fn matches(self, descriptor: DescriptorKind) -> bool {
        match self {
            HeapWriteKind::Buffer => matches!(
                descriptor,
                DescriptorKind::StorageTexelBuffer
                    | DescriptorKind::StorageBuffer
                    | DescriptorKind::StorageBufferDynamic
                    | DescriptorKind::Tensor
            ),
            HeapWriteKind::Image => descriptor == DescriptorKind::StorageImage,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WritableTargets {
    pub bindings: Vec<WritableBinding>,
    pub heap: Vec<HeapWriteKind>,
}

pub struct ModuleAccess {
    writable: Arc<WritableTargets>,
}

type WritableSet = Arc<WritableTargets>;
type ModuleCache = RwLock<BTreeMap<ObjectId, Option<Arc<ModuleAccess>>>>;
type PipelineCache = RwLock<BTreeMap<ObjectId, Option<WritableSet>>>;

fn module_cache() -> &'static ModuleCache {
    static CACHE: OnceLock<ModuleCache> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn pipeline_cache() -> &'static PipelineCache {
    static CACHE: OnceLock<PipelineCache> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn writable_of(bindings: &[&godray_shader::Binding]) -> Arc<Vec<WritableBinding>> {
    let mut out = BTreeSet::new();
    for binding in bindings {
        let image = match binding.kind {
            BindingKind::StorageImage { read_only: false } => true,
            BindingKind::StorageBuffer { read_only: false }
            | BindingKind::Tensor { read_only: false } => false,
            _ => continue,
        };
        out.insert(WritableBinding {
            group: binding.group,
            binding: binding.binding,
            image,
        });
    }
    Arc::new(out.into_iter().collect())
}

fn writable_from_access(
    access: &godray_shader::access::AccessSet,
    bindings: &[&godray_shader::Binding],
) -> Option<Arc<Vec<WritableBinding>>> {
    if !access.complete {
        return None;
    }
    let mut out = BTreeSet::new();
    for key in &access.writes {
        let binding = bindings
            .iter()
            .find(|binding| binding.group == key.space && binding.binding == key.binding)?;
        let image = match binding.kind {
            BindingKind::StorageImage { .. } => true,
            BindingKind::StorageBuffer { .. } => false,
            _ => return None,
        };
        out.insert(WritableBinding {
            group: key.space,
            binding: key.binding,
            image,
        });
    }
    Some(Arc::new(out.into_iter().collect()))
}

fn mapping_heap_kinds(
    bindings: &[WritableBinding],
    mappings: &[ShaderMapping],
) -> Vec<HeapWriteKind> {
    bindings
        .iter()
        .filter_map(move |binding| {
            let mapped = mappings.iter().any(|mapping| {
                mapping.descriptor_set == binding.group
                    && binding.binding >= mapping.first_binding
                    && binding.binding < mapping.first_binding.saturating_add(mapping.binding_count)
                    && matches!(
                        mapping.source,
                        MappingSource::ConstantOffset { .. }
                            | MappingSource::PushIndex { .. }
                            | MappingSource::IndirectIndex { .. }
                            | MappingSource::IndirectIndexArray { .. }
                            | MappingSource::ResourceHeapData { .. }
                            | MappingSource::ShaderRecordIndex { .. }
                    )
            });
            mapped.then_some(if binding.image {
                HeapWriteKind::Image
            } else {
                HeapWriteKind::Buffer
            })
        })
        .collect()
}

fn parse_module(code: &[u32]) -> Option<Arc<ModuleAccess>> {
    let reflection = Reflection::parse(code).ok()?;
    if !reflection.heap_complete {
        return None;
    }
    let all: Vec<&godray_shader::Binding> = reflection.bindings.iter().collect();
    let writable = godray_shader::access::spirv(code)
        .as_ref()
        .and_then(|access| writable_from_access(access, &all))
        .unwrap_or_else(|| writable_of(&all));
    let mut heap = BTreeSet::new();
    for binding in &reflection.heap_bindings {
        match binding.kind {
            BindingKind::StorageBuffer { read_only: false } => {
                heap.insert(HeapWriteKind::Buffer);
            }
            BindingKind::StorageImage { read_only: false } => {
                heap.insert(HeapWriteKind::Image);
            }
            _ => {}
        }
    }
    Some(Arc::new(ModuleAccess {
        writable: Arc::new(WritableTargets {
            bindings: writable.as_ref().clone(),
            heap: heap.into_iter().collect(),
        }),
    }))
}

fn parse_shader_object(
    code: &[u8],
    code_type: u32,
    mappings: &[ShaderMapping],
) -> Option<Arc<ModuleAccess>> {
    if code_type != SHADER_CODE_TYPE_SPIRV || code.is_empty() || !code.len().is_multiple_of(4) {
        return None;
    }
    let words: Vec<u32> = code
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect();
    let parsed = parse_module(&words)?;
    let mut heap: BTreeSet<HeapWriteKind> = parsed.writable.heap.iter().copied().collect();
    heap.extend(mapping_heap_kinds(&parsed.writable.bindings, mappings));
    Some(Arc::new(ModuleAccess {
        writable: Arc::new(WritableTargets {
            bindings: parsed.writable.bindings.clone(),
            heap: heap.into_iter().collect(),
        }),
    }))
}

pub fn note_shader_module(id: ObjectId, code: &[u32]) {
    let parsed = parse_module(code);
    module_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id, parsed);
}

fn module_access(module: ObjectId) -> Option<Arc<ModuleAccess>> {
    if let Some(found) = module_cache()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&module)
        .cloned()
    {
        return found;
    }
    let parsed = match crate::layer::state::object_clone_of(module) {
        Some(Object::Shader(shader)) => parse_module(&shader.code),
        Some(Object::ShaderObject(shader)) => {
            parse_shader_object(&shader.code, shader.code_type, &shader.mappings)
        }
        _ => None,
    };
    module_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(module, parsed.clone());
    parsed
}

pub fn module_writable(module: ObjectId) -> Option<Arc<WritableTargets>> {
    let access = module_access(module)?;
    Some(Arc::clone(&access.writable))
}

pub fn stage_matches_bind_point(bind_point: u32, stage: u32) -> bool {
    const GRAPHICS_STAGES: u32 = 0x1 | 0x2 | 0x4 | 0x8 | 0x10 | 0x40 | 0x80;
    const COMPUTE: u32 = 0x20;
    match bind_point {
        0 => stage & GRAPHICS_STAGES != 0,
        1 => stage & COMPUTE != 0,
        _ => true,
    }
}

pub fn overlay_pushed(
    base: &[DescriptorBindingContent],
    pushed: Option<&BTreeMap<(u32, u32), DescriptorBindingContent>>,
) -> Vec<DescriptorBindingContent> {
    let mut merged: BTreeMap<(u32, u32), &DescriptorBindingContent> = base
        .iter()
        .map(|binding| ((binding.binding, binding.array_index), binding))
        .collect();
    if let Some(pushed) = pushed {
        for (key, binding) in pushed {
            merged.insert(*key, binding);
        }
    }
    merged.into_values().cloned().collect()
}

fn pipeline_stages(pipeline: &Object) -> Option<Vec<PipelineStage>> {
    match pipeline {
        Object::GraphicsPipeline(graphics) => {
            let mut stages = graphics.stages.clone();
            for group in &graphics.shader_groups {
                stages.extend(group.stages.iter().cloned());
            }
            Some(stages)
        }
        Object::ComputePipeline(compute) => Some(vec![compute.stage.clone()]),
        Object::RayTracingPipeline(raytracing) => Some(raytracing.stages.clone()),
        _ => None,
    }
}

fn parse_pipeline(pipeline: ObjectId) -> Option<WritableTargets> {
    let object = crate::layer::state::object_clone_of(pipeline)?;
    let stages = pipeline_stages(&object)?;
    let mut bindings = BTreeSet::new();
    let mut heap = BTreeSet::new();
    for stage in stages {
        let targets = module_writable(stage.module)?;
        bindings.extend(targets.bindings.iter().copied());
        heap.extend(targets.heap.iter().copied());
        heap.extend(mapping_heap_kinds(&targets.bindings, &stage.mappings));
    }
    Some(WritableTargets {
        bindings: bindings.into_iter().collect(),
        heap: heap.into_iter().collect(),
    })
}

pub fn pipeline_writable(pipeline: ObjectId) -> Option<Arc<WritableTargets>> {
    if let Some(found) = pipeline_cache()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&pipeline)
        .cloned()
    {
        return found;
    }
    let parsed = parse_pipeline(pipeline).map(Arc::new);
    pipeline_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(pipeline, parsed.clone());
    parsed
}

fn descriptor_matches(binding: &DescriptorBindingContent, expected_image: bool) -> bool {
    if expected_image {
        binding.descriptor_type == DescriptorKind::StorageImage
    } else {
        matches!(
            binding.descriptor_type,
            DescriptorKind::StorageTexelBuffer
                | DescriptorKind::StorageBuffer
                | DescriptorKind::StorageBufferDynamic
                | DescriptorKind::Tensor
        )
    }
}

pub fn collect_targets(
    bindings: &[DescriptorBindingContent],
    writable: &[WritableBinding],
    set: u32,
    targets: &mut Vec<ObjectId>,
) {
    for binding in bindings {
        let Some(wanted) = writable
            .iter()
            .find(|wanted| wanted.group == set && wanted.binding == binding.binding)
        else {
            continue;
        };
        if !descriptor_matches(binding, wanted.image) {
            continue;
        }
        match &binding.content {
            DescriptorContent::Buffer { buffer, .. }
            | DescriptorContent::TexelBufferRange { buffer, .. } => targets.push(*buffer),
            DescriptorContent::Image { view, .. } => {
                if let Some(image) = crate::layer::emit::image_of_view_shared(*view) {
                    targets.push(image);
                }
            }
            DescriptorContent::TexelBuffer { view } => {
                if let Some(buffer) = crate::layer::emit::buffer_of_view_shared(*view) {
                    targets.push(buffer);
                }
            }
            DescriptorContent::Tensor { view } => {
                if let Some(tensor) = crate::layer::emit::tensor_of_view_shared(*view) {
                    targets.push(tensor);
                }
            }
            DescriptorContent::Unused
            | DescriptorContent::AccelerationStructure { .. }
            | DescriptorContent::DeviceAddress { .. }
            | DescriptorContent::InlineUniform { .. } => {}
        }
    }
}
