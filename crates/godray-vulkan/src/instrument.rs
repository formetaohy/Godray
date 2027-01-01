use ash::vk;
use godray_core::ObjectId;
use godray_model::vulkan::{
    ComputePipeline, GraphicsPipeline, Object, PipelineStage, SHADER_CODE_TYPE_SPIRV,
    Specialization, SpecializationConstant,
};

use crate::error::{Error, check};
use crate::object::Scene;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ModulePatch {
    #[default]
    Stage,
    InsertStage,
    RayTracingStage {
        stage_index: u32,
    },
    RayTracingGroup {
        group: u32,
        stage_index: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstrumentedTag {
    pub spec_id: u32,
    pub value: u32,
}

pub struct InstrumentedModule {
    pub pipeline: ObjectId,
    pub destination: ObjectId,
    pub stage: u32,
    pub module: ObjectId,
    pub original: ObjectId,
    pub spirv: Vec<u32>,
    pub spec_id: u32,
    pub patch: ModulePatch,
    pub offset: u64,
    pub tag: Option<InstrumentedTag>,
}

pub struct Instrumentation {
    pub modules: Vec<InstrumentedModule>,
    pub size: u64,
    pub mesh_output: Option<godray_shader::meshout::MeshOutput>,
    pub task_output: Option<godray_shader::meshout::TaskOutput>,
    pub slots: u64,
    pub prefixes: Vec<u64>,
    pub fill: Option<u8>,
    pub prefill: Vec<(u64, Vec<u8>)>,
}

#[derive(Clone, Copy, Debug)]
pub struct ShaderObjectBinding {
    pub original: ObjectId,
    pub alternate: ObjectId,
    pub stage: u32,
}

#[derive(Clone, Debug)]
pub enum ShaderProbeBinding {
    Pipeline {
        original: ObjectId,
        alternate: ObjectId,
        bind_point: u32,
    },
    ShaderObjects(Vec<ShaderObjectBinding>),
}

pub struct ShaderProbe {
    pub binding: ShaderProbeBinding,
    pub start: u32,
    pub end: u32,
    pub command: (u32, u32),
    pub instrumentation: Instrumentation,
}

#[derive(Clone, Copy, Debug)]
pub struct ShaderProbePushConstant {
    pub layout: ObjectId,
    pub offset: u32,
    pub value: u32,
}

#[derive(Clone, Debug)]
pub struct ShaderProbeWindow {
    pub binding: ShaderProbeBinding,
    pub start: u32,
    pub end: u32,
    pub push_constant: Option<ShaderProbePushConstant>,
}

pub struct ShaderProbeBatch {
    pub windows: Vec<ShaderProbeWindow>,
    pub instrumentation: Instrumentation,
    pub log_capacity: Option<u32>,
}

pub(crate) struct Output {
    pub buffer: vk::Buffer,
    pub memory: vk::DeviceMemory,
    pub bytes: u64,
}

pub(crate) fn apply_instrumentation(
    scene: &mut Scene,
    context: &crate::context::Context,
    capture: &crate::frame::Capture,
    instrumentation: &Instrumentation,
) -> Result<Output, Error> {
    let state = allocate_output(context, instrumentation.size)?;
    if let Some(fill) = instrumentation.fill {
        fill_output(context, &state, fill)?;
    }
    for (offset, bytes) in &instrumentation.prefill {
        let length = (bytes.len() as u64).min(state.bytes.saturating_sub(*offset));
        if length == 0 {
            continue;
        }
        let pointer = check("vkMapMemory", unsafe {
            context
                .device
                .map_memory(state.memory, *offset, length, vk::MemoryMapFlags::empty())
        })?;
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), length as usize);
            context.device.unmap_memory(state.memory);
        }
    }
    if !instrumentation.prefixes.is_empty()
        && let Some(output) = &instrumentation.mesh_output
    {
        let stride = u64::from(output.meshlet_stride);
        let mut bytes: Vec<u8> = Vec::new();
        for prefix in &instrumentation.prefixes {
            let offset = prefix
                .checked_mul(stride)
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| {
                    Error::UnsupportedCapture(format!(
                        "meshlet prefix {prefix} at stride {stride} exceeds the offset range the extraction buffer can hold"
                    ))
                })?;
            bytes.extend_from_slice(&offset.to_le_bytes());
        }
        let length = bytes.len().min(state.bytes as usize) as u64;
        if length > 0 {
            let pointer = check("vkMapMemory", unsafe {
                context
                    .device
                    .map_memory(state.memory, 0, length, vk::MemoryMapFlags::empty())
            })?;
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    pointer.cast::<u8>(),
                    length as usize,
                );
                context.device.unmap_memory(state.memory);
            }
        }
    }
    let info = vk::BufferDeviceAddressInfo::default().buffer(state.buffer);
    let address = context.buffer_address(&info)?;
    let mut pipeline_groups: std::collections::BTreeMap<
        (ObjectId, ObjectId),
        Vec<&InstrumentedModule>,
    > = std::collections::BTreeMap::new();
    let mut shader_object_groups: std::collections::BTreeMap<
        (ObjectId, Option<u32>),
        Vec<&InstrumentedModule>,
    > = std::collections::BTreeMap::new();
    let mut graphics_tasks: Vec<(ObjectId, GraphicsPipeline)> = Vec::new();
    for module in &instrumentation.modules {
        let Some(object) = capture
            .objects
            .get(module.pipeline)
            .map(|entry| &entry.object)
        else {
            return Err(Error::MissingObject(module.pipeline.raw()));
        };
        match object {
            Object::ShaderObject(_) => {
                let members =
                    crate::shader_probe::shader_object_link_group(capture, module.pipeline)?;
                let Some(anchor) = members.first().copied() else {
                    return Err(Error::MissingObject(module.pipeline.raw()));
                };
                if !members.contains(&module.pipeline) {
                    return Err(Error::UnsupportedCapture(format!(
                        "shader object {} is missing from its linked shader object group",
                        module.pipeline.raw()
                    )));
                }
                let mode = if module.destination == module.pipeline {
                    None
                } else {
                    Some(module.destination.raw().wrapping_sub(module.pipeline.raw()))
                };
                shader_object_groups
                    .entry((anchor, mode))
                    .or_default()
                    .push(module);
            }
            _ => {
                if scene.shaders.contains_key(&module.module) {
                    pipeline_groups
                        .entry((module.pipeline, module.destination))
                        .or_default()
                        .push(module);
                    continue;
                }
                let subject = format!("instrumented shader #{}", module.module.raw());
                let lowered = crate::lower::lower_words(context, &module.spirv, &subject)?;
                let code = lowered.as_deref().unwrap_or(&module.spirv);
                let create = vk::ShaderModuleCreateInfo::default().code(code);
                let handle = check("vkCreateShaderModule", unsafe {
                    context.device.create_shader_module(&create, None)
                })?;
                scene.shaders.insert(module.module, handle);
                scene.register_owner(module.module, scene.owner(module.pipeline)?);
                pipeline_groups
                    .entry((module.pipeline, module.destination))
                    .or_default()
                    .push(module);
            }
        }
    }
    for ((pipeline_id, destination), modules) in pipeline_groups {
        let Some(entry) = capture.objects.get(pipeline_id) else {
            return Err(Error::MissingObject(pipeline_id.raw()));
        };
        match &entry.object {
            Object::GraphicsPipeline(pipeline) => {
                let mut patched: GraphicsPipeline = pipeline.as_ref().clone();
                for module in &modules {
                    let address = module_address(address, module)?;
                    if module.patch == ModulePatch::InsertStage {
                        let mut stage = PipelineStage {
                            stage: module.stage,
                            module: module.module,
                            entry_point: "main".to_owned(),
                            specialization: Specialization::default(),
                            mappings: Vec::new(),
                            node: None,
                            robustness: None,
                        };
                        merge_module_specialization(&mut stage.specialization, module, address);
                        patched.stages.push(stage);
                        continue;
                    }
                    for stage in patched.stages.iter_mut() {
                        if stage.stage == module.stage && stage.module == module.original {
                            stage.module = module.module;
                            merge_module_specialization(&mut stage.specialization, module, address);
                        }
                    }
                }
                graphics_tasks.push((destination, patched));
            }
            Object::ComputePipeline(pipeline) => {
                let mut patched: ComputePipeline = pipeline.clone();
                for module in &modules {
                    let address = module_address(address, module)?;
                    if patched.stage.stage == module.stage
                        && patched.stage.module == module.original
                    {
                        patched.stage.module = module.module;
                        merge_module_specialization(
                            &mut patched.stage.specialization,
                            module,
                            address,
                        );
                    }
                }
                let previous = scene.compute_pipelines.get(&destination).copied();
                scene.create_compute_pipeline(context, destination, &patched)?;
                let handle = *scene
                    .compute_pipelines
                    .get(&destination)
                    .expect("instrumented compute pipeline was created");
                if let Some(previous) = previous
                    && previous != handle
                {
                    unsafe { context.device.destroy_pipeline(previous, None) };
                }
            }
            Object::RayTracingPipeline(pipeline) => {
                let mut patched: godray_model::vulkan::RayTracingPipeline =
                    crate::frame::raytracing::flatten(capture, pipeline)
                        .map_err(|error| Error::UnsupportedCapture(error.to_string()))?;
                for module in &modules {
                    let module_address = module_address(address, module)?;
                    match module.patch {
                        ModulePatch::InsertStage => {
                            return Err(Error::UnsupportedCapture(format!(
                                "ray tracing pipeline {} cannot insert a shader stage",
                                pipeline_id.raw()
                            )));
                        }
                        ModulePatch::Stage => {
                            patch_matching_stage(&mut patched, module, module_address);
                        }
                        ModulePatch::RayTracingStage { stage_index } => {
                            let stage = patched.stages.get_mut(stage_index as usize).ok_or_else(
                                || {
                                    Error::UnsupportedCapture(format!(
                                        "ray tracing pipeline {} has no shader stage {stage_index}",
                                        pipeline_id.raw()
                                    ))
                                },
                            )?;
                            verify_ray_stage(pipeline_id, stage_index, stage, module)?;
                            stage.module = module.module;
                            merge_module_specialization(
                                &mut stage.specialization,
                                module,
                                module_address,
                            );
                        }
                        ModulePatch::RayTracingGroup { group, stage_index } => {
                            let original = patched
                                .stages
                                .get(stage_index as usize)
                                .cloned()
                                .ok_or_else(|| {
                                    Error::UnsupportedCapture(format!(
                                        "ray tracing pipeline {} has no shader stage {stage_index}",
                                        pipeline_id.raw()
                                    ))
                                })?;
                            verify_ray_stage(pipeline_id, stage_index, &original, module)?;
                            let mut cloned = original;
                            cloned.module = module.module;
                            merge_module_specialization(
                                &mut cloned.specialization,
                                module,
                                module_address,
                            );
                            let new_index = u32::try_from(patched.stages.len()).map_err(|_| {
                                Error::UnsupportedCapture(
                                    "ray tracing pipeline has too many stages to clone one"
                                        .to_owned(),
                                )
                            })?;
                            patched.stages.push(cloned);
                            let entry =
                                patched.groups.get_mut(group as usize).ok_or_else(|| {
                                    Error::UnsupportedCapture(format!(
                                        "ray tracing pipeline {} has no shader group {group}",
                                        pipeline_id.raw()
                                    ))
                                })?;
                            let mut rewired = false;
                            for shader in [
                                &mut entry.general,
                                &mut entry.closest_hit,
                                &mut entry.any_hit,
                                &mut entry.intersection,
                            ] {
                                if *shader == stage_index {
                                    *shader = new_index;
                                    rewired = true;
                                }
                            }
                            if !rewired {
                                return Err(Error::UnsupportedCapture(format!(
                                    "ray tracing pipeline {} shader group {group} does not reference stage {stage_index}",
                                    pipeline_id.raw()
                                )));
                            }
                        }
                    }
                }
                let captured = capture
                    .shader_group_handles(pipeline_id)
                    .ok_or(Error::MissingShaderGroupHandles(pipeline_id))?;
                let previous = scene.ray_tracing_pipelines.get(&destination).copied();
                scene.register_owner(destination, scene.owner(pipeline_id)?);
                scene.create_ray_tracing_pipeline(context, destination, &patched, &captured)?;
                let handle = *scene
                    .ray_tracing_pipelines
                    .get(&destination)
                    .expect("instrumented ray tracing pipeline was created");
                if let Some(previous) = previous
                    && previous != handle
                {
                    unsafe { context.device.destroy_pipeline(previous, None) };
                }
            }
            _ => return Err(Error::MissingObject(pipeline_id.raw())),
        }
    }
    if !graphics_tasks.is_empty() {
        let tables = scene.tables_view();
        let linked: std::collections::BTreeMap<ObjectId, vk::Pipeline> = scene
            .graphics_pipelines
            .iter()
            .map(|(id, handle)| (*id, *handle))
            .collect();
        let target = crate::pipeline::CompileTarget::of(context);
        let workers = std::thread::available_parallelism()
            .map(std::num::NonZero::get)
            .unwrap_or(1)
            .min(graphics_tasks.len())
            .max(1);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let tables = &tables;
            let linked = &linked;
            let target = &target;
            let tasks = &graphics_tasks;
            let next = &next;
            let sender = &sender;
            for _ in 0..workers {
                scope.spawn(move || {
                    loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((destination, pipeline)) = tasks.get(index) else {
                            break;
                        };
                        let result = crate::pipeline::compile_graphics(
                            tables,
                            linked,
                            target,
                            *destination,
                            pipeline,
                            None,
                        );
                        if sender.send((*destination, result)).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        drop(sender);
        let mut handles = Vec::with_capacity(graphics_tasks.len());
        let mut failure = None;
        for (destination, result) in receiver {
            match result {
                Ok(handle) => handles.push((destination, handle)),
                Err(error) => {
                    if failure.is_none() {
                        failure = Some(error);
                    }
                }
            }
        }
        if let Some(error) = failure {
            for (_, handle) in handles {
                unsafe { context.device.destroy_pipeline(handle, None) };
            }
            return Err(error);
        }
        for (destination, handle) in handles {
            let previous = scene.graphics_pipelines.insert(destination, handle);
            if let Some(previous) = previous
                && previous != handle
            {
                unsafe { context.device.destroy_pipeline(previous, None) };
            }
        }
    }
    for ((anchor, mode), modules) in shader_object_groups {
        let first = modules[0];
        let members = crate::shader_probe::shader_object_link_group(capture, anchor)?;
        for module in &modules {
            if !members.contains(&module.pipeline) {
                return Err(Error::UnsupportedCapture(
                    "shader object instrumentation grouped modules from different linked shader object groups"
                        .to_owned(),
                ));
            }
            let current = if module.destination == module.pipeline {
                None
            } else {
                Some(module.destination.raw().wrapping_sub(module.pipeline.raw()))
            };
            if current != mode {
                return Err(Error::UnsupportedCapture(
                    "shader object instrumentation mixes alternate and in-place shader object replacements"
                        .to_owned(),
                ));
            }
        }
        let mut patches = std::collections::BTreeMap::new();
        for module in modules {
            let Some(Object::ShaderObject(shader)) = capture
                .objects
                .get(module.pipeline)
                .map(|entry| &entry.object)
            else {
                return Err(Error::MissingObject(module.pipeline.raw()));
            };
            if shader.code_type != SHADER_CODE_TYPE_SPIRV {
                return Err(Error::UnsupportedCapture(format!(
                    "shader object {} does not carry SPIR-V code, which instrumentation requires",
                    module.pipeline.raw()
                )));
            }
            if module.stage != 0 && shader.stage != 0 && shader.stage & module.stage == 0 {
                return Err(Error::UnsupportedCapture(format!(
                    "shader object {} was created for stage flags {:#x}, not {:#x}",
                    module.pipeline.raw(),
                    shader.stage,
                    module.stage
                )));
            }
            let mut patched = shader.clone();
            patched.code = module
                .spirv
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect();
            merge_module_specialization(
                &mut patched.specialization,
                module,
                module_address(address, module)?,
            );
            if patches.insert(module.pipeline, patched).is_some() {
                return Err(Error::UnsupportedCapture(format!(
                    "shader object {} received more than one instrumented replacement",
                    module.pipeline.raw()
                )));
            }
        }
        match mode {
            None => scene.replace_shader_object_group(context, capture, &patches)?,
            Some(base) => {
                let owner = scene.owner(first.pipeline)?;
                let mut entries = Vec::with_capacity(members.len());
                for member in &members {
                    if scene.owner(*member)? != owner {
                        return Err(Error::UnsupportedCapture(format!(
                            "linked shader object group of {} spans multiple captured devices",
                            member.raw()
                        )));
                    }
                    let model = match patches.get(member) {
                        Some(patched) => patched.clone(),
                        None => match capture.objects.get(*member).map(|entry| &entry.object) {
                            Some(Object::ShaderObject(original)) => original.clone(),
                            _ => return Err(Error::MissingObject(member.raw())),
                        },
                    };
                    let destination = ObjectId::from_raw(base.wrapping_add(member.raw()));
                    scene.register_owner(destination, owner);
                    entries.push((destination, model));
                }
                scene.install_shader_object_group(context, owner, &entries)?;
            }
        }
    }
    Ok(state)
}

fn module_address(address: u64, module: &InstrumentedModule) -> Result<u64, Error> {
    address.checked_add(module.offset).ok_or_else(|| {
        Error::UnsupportedCapture("instrumentation output address overflows".to_owned())
    })
}

fn merge_module_specialization(
    specialization: &mut Specialization,
    module: &InstrumentedModule,
    address: u64,
) {
    merge_specialization_bytes(specialization, module.spec_id, &address.to_le_bytes());
    if let Some(tag) = module.tag {
        merge_specialization_bytes(specialization, tag.spec_id, &tag.value.to_le_bytes());
    }
}

fn patch_matching_stage(
    pipeline: &mut godray_model::vulkan::RayTracingPipeline,
    module: &InstrumentedModule,
    address: u64,
) {
    for stage in &mut pipeline.stages {
        if stage.stage == module.stage && stage.module == module.original {
            stage.module = module.module;
            merge_module_specialization(&mut stage.specialization, module, address);
        }
    }
}

fn verify_ray_stage(
    pipeline: ObjectId,
    stage_index: u32,
    stage: &PipelineStage,
    module: &InstrumentedModule,
) -> Result<(), Error> {
    if stage.stage != module.stage || stage.module != module.original {
        return Err(Error::UnsupportedCapture(format!(
            "ray tracing pipeline {} shader stage {stage_index} no longer matches the instrumented {} shader",
            pipeline.raw(),
            module.stage
        )));
    }
    Ok(())
}

fn merge_specialization_bytes(specialization: &mut Specialization, spec_id: u32, bytes: &[u8]) {
    let offset = specialization.data.len() as u32;
    specialization.data.extend_from_slice(bytes);
    specialization
        .constants
        .retain(|constant| constant.id != spec_id);
    specialization.constants.push(SpecializationConstant {
        id: spec_id,
        offset,
        size: bytes.len() as u32,
    });
}

fn allocate_output(context: &crate::context::Context, size: u64) -> Result<Output, Error> {
    let info = vk::BufferCreateInfo::default()
        .size(size.max(1))
        .usage(
            vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::TRANSFER_SRC
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        )
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = check("vkCreateBuffer", unsafe {
        context.device.create_buffer(&info, None)
    })?;
    let requirements = unsafe { context.device.get_buffer_memory_requirements(buffer) };
    let visible = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    let memory_type = context
        .find_memory_type(
            requirements.memory_type_bits,
            visible,
            vk::MemoryPropertyFlags::empty(),
        )
        .ok_or(Error::UnsupportedCapture(
            "instrumentation found no host visible memory for its output buffer".to_owned(),
        ))?;
    let mut address_info =
        vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
    let allocate = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size.max(1))
        .memory_type_index(memory_type)
        .push_next(&mut address_info);
    let memory = check("vkAllocateMemory", unsafe {
        context.device.allocate_memory(&allocate, None)
    })?;
    check("vkBindBufferMemory", unsafe {
        context.device.bind_buffer_memory(buffer, memory, 0)
    })?;
    Ok(Output {
        buffer,
        memory,
        bytes: requirements.size.max(1),
    })
}

fn fill_output(context: &crate::context::Context, state: &Output, byte: u8) -> Result<(), Error> {
    let size = state.bytes.max(1);
    let pointer = check("vkMapMemory", unsafe {
        context
            .device
            .map_memory(state.memory, 0, size, vk::MemoryMapFlags::empty())
    })?;
    unsafe {
        std::ptr::write_bytes(pointer.cast::<u8>(), byte, size as usize);
        context.device.unmap_memory(state.memory);
    }
    Ok(())
}

pub(crate) fn read_output(
    context: &crate::context::Context,
    state: &Output,
    size: u64,
) -> Result<Vec<u8>, Error> {
    let size = size.min(state.bytes).max(1);
    let pointer = check("vkMapMemory", unsafe {
        context
            .device
            .map_memory(state.memory, 0, size, vk::MemoryMapFlags::empty())
    })?;
    let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size as usize) }.to_vec();
    unsafe {
        context.device.unmap_memory(state.memory);
    }
    Ok(bytes)
}

pub(crate) fn read_log_output(
    context: &crate::context::Context,
    state: &Output,
    capacity: u32,
) -> Result<Vec<u8>, Error> {
    let size = state.bytes.min(u64::from(capacity) * 8 + 8).max(8);
    let pointer = check("vkMapMemory", unsafe {
        context
            .device
            .map_memory(state.memory, 0, size, vk::MemoryMapFlags::empty())
    })?;
    let header = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), 8) };
    let count = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let records = count.min(capacity);
    let length = (8u64 + u64::from(records) * 8).min(size) as usize;
    let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), length) }.to_vec();
    unsafe {
        context.device.unmap_memory(state.memory);
    }
    Ok(bytes)
}

pub(crate) fn destroy_output(context: &crate::context::Context, state: Output) {
    unsafe {
        context.device.destroy_buffer(state.buffer, None);
        context.device.free_memory(state.memory, None);
    }
}
