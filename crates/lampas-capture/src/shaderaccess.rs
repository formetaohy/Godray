use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock, RwLock};

use lampas_core::ObjectId;
use lampas_model::vulkan::{
    DescriptorBindingContent, DescriptorContent, DescriptorKind, Object, PipelineStage,
};
use lampas_shader::BindingKind;
use lampas_shader::reflect::Reflection;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct WritableBinding {
    pub group: u32,
    pub binding: u32,
    pub image: bool,
}

pub struct ModuleAccess {
    writable: Arc<Vec<WritableBinding>>,
}

type WritableSet = Arc<Vec<WritableBinding>>;
type ModuleCache = RwLock<BTreeMap<ObjectId, Option<Arc<ModuleAccess>>>>;
type PipelineCache = RwLock<BTreeMap<ObjectId, Option<WritableSet>>>;
const SPIRV_CODE_TYPE: u32 = 1;

fn module_cache() -> &'static ModuleCache {
    static CACHE: OnceLock<ModuleCache> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn pipeline_cache() -> &'static PipelineCache {
    static CACHE: OnceLock<PipelineCache> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn writable_of(bindings: &[&lampas_shader::Binding]) -> Arc<Vec<WritableBinding>> {
    let mut out = BTreeSet::new();
    for binding in bindings {
        let image = match binding.kind {
            BindingKind::StorageImage { read_only: false } => true,
            BindingKind::StorageBuffer { read_only: false } => false,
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

fn parse_module(code: &[u32]) -> Option<Arc<ModuleAccess>> {
    let reflection = Reflection::parse(code).ok()?;
    let all: Vec<&lampas_shader::Binding> = reflection.bindings.iter().collect();
    Some(Arc::new(ModuleAccess {
        writable: writable_of(&all),
    }))
}

fn parse_shader_object(code: &[u8], code_type: u32) -> Option<Arc<ModuleAccess>> {
    if code_type != SPIRV_CODE_TYPE || code.is_empty() || !code.len().is_multiple_of(4) {
        return None;
    }
    let words: Vec<u32> = code
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect();
    parse_module(&words)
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
    let parsed = match crate::state::object_clone_of(module) {
        Some(Object::Shader(shader)) => parse_module(&shader.code),
        Some(Object::ShaderObject(shader)) => parse_shader_object(&shader.code, shader.code_type),
        _ => None,
    };
    module_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(module, parsed.clone());
    parsed
}

pub fn module_writable(module: ObjectId) -> Option<Arc<Vec<WritableBinding>>> {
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

fn parse_pipeline(pipeline: ObjectId) -> Option<Vec<WritableBinding>> {
    let object = crate::state::object_clone_of(pipeline)?;
    let stages = pipeline_stages(&object)?;
    let mut out = BTreeSet::new();
    for stage in stages {
        let bindings = module_writable(stage.module)?;
        out.extend(bindings.iter().copied());
    }
    Some(out.into_iter().collect())
}

pub fn pipeline_writable(pipeline: ObjectId) -> Option<Arc<Vec<WritableBinding>>> {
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
                if let Some(image) = crate::emit::image_of_view_shared(*view) {
                    targets.push(image);
                }
            }
            DescriptorContent::TexelBuffer { view } => {
                if let Some(buffer) = crate::emit::buffer_of_view_shared(*view) {
                    targets.push(buffer);
                }
            }
            DescriptorContent::Tensor { view } => {
                if let Some(tensor) = crate::emit::tensor_of_view_shared(*view) {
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
