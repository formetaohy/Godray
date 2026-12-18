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

struct ModuleAccess {
    all: Arc<Vec<WritableBinding>>,
}

type WritableSet = Arc<Vec<WritableBinding>>;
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
        all: writable_of(&all),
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
    let Some(Object::Shader(shader)) = crate::state::object_clone_of(module) else {
        return None;
    };
    let parsed = parse_module(&shader.code);
    module_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(module, parsed.clone());
    parsed
}

fn module_writable(module: ObjectId, _entry_point: &str) -> Option<Arc<Vec<WritableBinding>>> {
    let access = module_access(module)?;
    Some(Arc::clone(&access.all))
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
        let bindings = module_writable(stage.module, &stage.entry_point)?;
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
