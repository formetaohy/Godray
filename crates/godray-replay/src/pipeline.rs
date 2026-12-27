use std::ffi::{CString, c_void};

use ash::vk;
use ash::vk::Handle;
use godray_core::ObjectId;
use godray_frame::Capture;
use godray_model::vulkan::{
    Command, DescriptorSetLayout, GraphicsPipeline, Object, PipelineLayout, PipelineStage,
    StencilOpState, pipeline_state,
};

use crate::context::{Context, c_string, raw_stage_flags};
use crate::error::{Error, check};
use crate::federation::Federation;
use crate::object::Scene;

#[derive(Clone)]
pub struct CompileTarget {
    pub device: ash::Device,
    pub pipeline_cache: vk::PipelineCache,
    pub ray_tracing: ash::khr::ray_tracing_pipeline::Device,
    pub nv_ray_tracing: ash::nv::ray_tracing::Device,
    pub data_graph: Option<crate::context::FnCreateDataGraphPipelinesArm>,
    pub execution_graph: Option<crate::context::FnCreateExecutionGraphPipelinesAmdx>,
    pub extensions: Vec<String>,
    pub device_api_version: u32,
    pub state_override: godray_model::StateOverride,
}

impl CompileTarget {
    pub fn of(context: &Context) -> Self {
        Self {
            device: context.device.clone(),
            pipeline_cache: context.pipeline_cache,
            ray_tracing: context.ray_tracing.clone(),
            nv_ray_tracing: context.nv_ray_tracing.clone(),
            data_graph: context.optional.create_data_graph_pipelines_arm,
            execution_graph: context.optional.create_execution_graph_pipelines_amdx,
            extensions: context.extensions.clone(),
            device_api_version: context.device_api_version,
            state_override: godray_model::StateOverride::default(),
        }
    }

    pub fn with_state_override(mut self, state_override: godray_model::StateOverride) -> Self {
        self.state_override = state_override;
        self
    }

    fn has_extension(&self, name: &str) -> bool {
        self.extensions.iter().any(|extension| extension == name)
    }

    fn supports_robustness(&self) -> bool {
        self.device_api_version >= ((1 << 22) | (4 << 12))
            || self.has_extension("VK_EXT_pipeline_robustness")
    }
}

pub fn split_by_realm(
    inputs: PipelineInputs,
    scene: &Scene,
    realms: usize,
) -> Result<Vec<(usize, PipelineInputs)>, Error> {
    fn attributed(scene: &Scene, id: ObjectId, realms: usize) -> Result<usize, Error> {
        let owner = scene.owner(id)?;
        if owner >= realms {
            return Err(Error::DeviceOutOfRange {
                object: id,
                device: owner as u32,
                realms,
            });
        }
        Ok(owner)
    }
    fn group(
        grouped: &mut std::collections::BTreeMap<usize, PipelineInputs>,
        realm: usize,
    ) -> &mut PipelineInputs {
        grouped.entry(realm).or_insert_with(|| PipelineInputs {
            tables: PipelineTables::default(),
            graphics: Vec::new(),
            compute: Vec::new(),
            ray_tracing: Vec::new(),
            data_graph: Vec::new(),
            execution_graph: Vec::new(),
        })
    }
    let mut grouped: std::collections::BTreeMap<usize, PipelineInputs> =
        std::collections::BTreeMap::new();
    let tables = inputs.tables;
    for (id, pipeline) in inputs.graphics {
        let realm = attributed(scene, id, realms)?;
        group(&mut grouped, realm).graphics.push((id, pipeline));
    }
    for (id, pipeline) in inputs.compute {
        let realm = attributed(scene, id, realms)?;
        group(&mut grouped, realm).compute.push((id, pipeline));
    }
    for (id, pipeline) in inputs.ray_tracing {
        let realm = attributed(scene, id, realms)?;
        group(&mut grouped, realm).ray_tracing.push((id, pipeline));
    }
    for (id, pipeline) in inputs.data_graph {
        let realm = attributed(scene, id, realms)?;
        group(&mut grouped, realm).data_graph.push((id, pipeline));
    }
    for (id, pipeline) in inputs.execution_graph {
        let realm = attributed(scene, id, realms)?;
        group(&mut grouped, realm)
            .execution_graph
            .push((id, pipeline));
    }
    let mut result = Vec::new();
    for (realm, mut inputs) in grouped {
        let mut shaders = std::collections::BTreeMap::new();
        for (id, handle) in &tables.shaders {
            if scene.owner(*id)? == realm {
                shaders.insert(*id, *handle);
            }
        }
        let mut pipeline_layouts = std::collections::BTreeMap::new();
        for (id, handle) in &tables.pipeline_layouts {
            if scene.owner(*id)? == realm {
                pipeline_layouts.insert(*id, *handle);
            }
        }
        let mut render_passes = std::collections::BTreeMap::new();
        for (id, handle) in &tables.render_passes {
            if scene.owner(*id)? == realm {
                render_passes.insert(*id, *handle);
            }
        }
        let mut buffer_addresses = std::collections::BTreeMap::new();
        for (id, address) in &tables.buffer_addresses {
            if scene.owner(*id)? == realm {
                buffer_addresses.insert(*id, *address);
            }
        }
        let mut ycbcr_conversions = std::collections::HashMap::new();
        for (id, handle) in &tables.ycbcr_conversions {
            if scene.owner(*id)? == realm {
                ycbcr_conversions.insert(*id, *handle);
            }
        }
        let mut pipeline_binaries = std::collections::BTreeMap::new();
        for (id, handle) in &tables.pipeline_binaries {
            if scene.owner(*id)? == realm {
                pipeline_binaries.insert(*id, *handle);
            }
        }
        inputs.tables = PipelineTables {
            shaders,
            pipeline_layouts,
            render_passes,
            buffer_addresses,
            ycbcr_conversions,
            pipeline_binaries,
        };
        result.push((realm, inputs));
    }
    Ok(result)
}

#[derive(Clone, Default)]
pub struct PipelineTables {
    pub shaders: std::collections::BTreeMap<ObjectId, vk::ShaderModule>,
    pub pipeline_layouts: std::collections::BTreeMap<ObjectId, vk::PipelineLayout>,
    pub render_passes: std::collections::BTreeMap<ObjectId, vk::RenderPass>,
    pub buffer_addresses: std::collections::BTreeMap<ObjectId, vk::DeviceAddress>,
    pub ycbcr_conversions: std::collections::HashMap<ObjectId, vk::SamplerYcbcrConversion>,
    pub pipeline_binaries: std::collections::BTreeMap<ObjectId, u64>,
}

fn replay_pipeline_flags(flags: u32) -> vk::PipelineCreateFlags {
    let descriptor_buffer = vk::PipelineCreateFlags::DESCRIPTOR_BUFFER_EXT.as_raw();
    let defer_compile = vk::PipelineCreateFlags::DEFER_COMPILE_NV.as_raw();
    vk::PipelineCreateFlags::from_raw(flags & !descriptor_buffer & !defer_compile)
}

fn replay_pipeline_flags2(flags2: u64, target: &CompileTarget) -> u64 {
    const DISALLOW_OPACITY_MICROMAP_BIT_ARM: u64 = 0x20_0000_0000;
    if target.has_extension("VK_ARM_pipeline_opacity_micromap") {
        flags2
    } else {
        flags2 & !DISALLOW_OPACITY_MICROMAP_BIT_ARM
    }
}

fn robustness_info(
    robustness: &godray_model::vulkan::PipelineRobustness,
) -> vk::PipelineRobustnessCreateInfoEXT<'static> {
    vk::PipelineRobustnessCreateInfoEXT::default()
        .storage_buffers(vk::PipelineRobustnessBufferBehaviorEXT::from_raw(
            robustness.storage_buffers as i32,
        ))
        .uniform_buffers(vk::PipelineRobustnessBufferBehaviorEXT::from_raw(
            robustness.uniform_buffers as i32,
        ))
        .vertex_inputs(vk::PipelineRobustnessBufferBehaviorEXT::from_raw(
            robustness.vertex_inputs as i32,
        ))
        .images(vk::PipelineRobustnessImageBehaviorEXT::from_raw(
            robustness.images as i32,
        ))
}

#[repr(C)]
struct ChainHeader {
    s_type: i32,
    p_next: *mut c_void,
}

struct PipelineBinaryChain {
    handles: Vec<u64>,
    info: godray_model::vulkan::binary::PipelineBinaryInfoKhr,
}

impl PipelineBinaryChain {
    fn build(tables: &PipelineTables, binaries: &[ObjectId]) -> Result<Option<Self>, Error> {
        if binaries.is_empty() {
            return Ok(None);
        }
        let handles = binaries
            .iter()
            .map(|id| {
                tables
                    .pipeline_binaries
                    .get(id)
                    .copied()
                    .ok_or(Error::MissingObject(id.raw()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let info = godray_model::vulkan::binary::PipelineBinaryInfoKhr {
            s_type: godray_model::vulkan::binary::STRUCTURE_TYPE_PIPELINE_BINARY_INFO_KHR,
            p_next: std::ptr::null(),
            binary_count: u32::try_from(handles.len()).map_err(|_| {
                Error::UnsupportedCapture(
                    "a pipeline references more binaries than Vulkan can report".to_owned(),
                )
            })?,
            p_pipeline_binaries: handles.as_ptr(),
        };
        Ok(Some(Self { handles, info }))
    }

    fn attach(&mut self, chain: *const std::ffi::c_void) -> *const std::ffi::c_void {
        let _ = &self.handles;
        self.info.p_next = chain;
        (&self.info as *const godray_model::vulkan::binary::PipelineBinaryInfoKhr).cast()
    }
}

fn chain_nodes(nodes: &mut [Option<*mut c_void>]) -> *mut c_void {
    let mut head: *mut c_void = std::ptr::null_mut();
    for node in nodes.iter_mut().rev().flatten() {
        unsafe { (*node.cast::<ChainHeader>()).p_next = head };
        head = *node;
    }
    head
}

#[derive(Clone)]
pub struct PipelineInputs {
    pub tables: PipelineTables,
    pub graphics: Vec<(ObjectId, GraphicsPipeline)>,
    pub compute: Vec<(ObjectId, godray_model::vulkan::ComputePipeline)>,
    pub ray_tracing: Vec<(ObjectId, godray_model::vulkan::RayTracingPipeline)>,
    pub data_graph: Vec<(ObjectId, godray_model::vulkan::DataGraphPipeline)>,
    pub execution_graph: Vec<(ObjectId, godray_model::vulkan::ExecutionGraphPipeline)>,
}

fn include_libraries(capture: &Capture, used: &mut std::collections::BTreeSet<ObjectId>) {
    let mut queue: Vec<ObjectId> = used.iter().copied().collect();
    while let Some(id) = queue.pop() {
        let references = match capture.objects.get(id).map(|entry| &entry.object) {
            Some(Object::GraphicsPipeline(pipeline)) => {
                let mut references = pipeline.libraries.clone();
                references.extend(pipeline.referenced_pipelines.iter().copied());
                references
            }
            Some(Object::RayTracingPipeline(pipeline)) => pipeline.libraries.clone(),
            Some(Object::ExecutionGraphPipeline(pipeline)) => pipeline
                .libraries
                .iter()
                .copied()
                .chain(pipeline.base_pipeline)
                .collect(),
            _ => continue,
        };
        for reference in references {
            if used.insert(reference) {
                queue.push(reference);
            }
        }
    }
}

impl PipelineInputs {
    pub fn collect(scene: &Scene, capture: &Capture) -> Result<Option<Self>, Error> {
        let mut bound = std::collections::BTreeSet::new();
        for recording in capture.recordings.keys() {
            let mut stream = capture.command_stream(*recording)?;
            while let Some(command) = stream.next_command() {
                let command = command?;
                match &*command {
                    Command::BindPipeline { pipeline, .. }
                    | Command::BindPipelineShaderGroup { pipeline, .. } => {
                        bound.insert(*pipeline);
                    }
                    Command::ExecuteGeneratedCommands { info } => {
                        if let Some(pipeline) = info.pipeline() {
                            bound.insert(pipeline);
                        }
                    }
                    _ => {}
                }
            }
        }
        for entry in capture.objects.iter() {
            if let Object::IndirectExecutionSet(set) = &entry.object {
                bound.extend(set.pipelines.iter().copied().filter(|id| !id.is_none()));
            }
        }
        let compute_dgc = capture.objects.iter().any(|entry| {
            matches!(
                &entry.object,
                Object::IndirectCommandsLayoutNv(layout) if layout.bind_point == 1
            )
        });
        if compute_dgc {
            for entry in capture.objects.iter() {
                if matches!(&entry.object, Object::ComputePipeline(_)) {
                    bound.insert(entry.id);
                }
            }
        }
        include_libraries(capture, &mut bound);
        let mut graphics = Vec::new();
        let mut compute = Vec::new();
        let mut ray_tracing = Vec::new();
        for entry in capture.objects.iter() {
            if matches!(
                &entry.object,
                Object::DataGraphPipeline(_) | Object::ExecutionGraphPipeline(_)
            ) {
                bound.insert(entry.id);
            }
        }
        include_libraries(capture, &mut bound);
        for entry in capture.objects.iter() {
            if !bound.contains(&entry.id) {
                continue;
            }
            match &entry.object {
                Object::GraphicsPipeline(pipeline) => {
                    graphics.push((entry.id, pipeline.as_ref().clone()))
                }
                Object::ComputePipeline(pipeline) => compute.push((entry.id, pipeline.clone())),
                Object::RayTracingPipeline(pipeline) => {
                    ray_tracing.push((entry.id, pipeline.clone()))
                }
                _ => {}
            }
        }
        let mut data_graph = Vec::new();
        for entry in capture.objects.iter() {
            if let Object::DataGraphPipeline(pipeline) = &entry.object {
                data_graph.push((entry.id, pipeline.as_ref().clone()));
            }
        }
        let mut execution_graph = Vec::new();
        for entry in capture.objects.iter() {
            if let Object::ExecutionGraphPipeline(pipeline) = &entry.object {
                execution_graph.push((entry.id, pipeline.as_ref().clone()));
            }
        }
        let referenced: std::collections::BTreeSet<ObjectId> = graphics
            .iter()
            .flat_map(|(_, pipeline)| pipeline.referenced_pipelines.iter().copied())
            .collect();
        let indirect = vk::PipelineCreateFlags::INDIRECT_BINDABLE_NV.as_raw();
        for (id, pipeline) in graphics.iter_mut() {
            if referenced.contains(id) && !bound.contains(id) {
                pipeline.flags &= !indirect;
            }
        }
        if graphics.is_empty()
            && compute.is_empty()
            && ray_tracing.is_empty()
            && data_graph.is_empty()
            && execution_graph.is_empty()
        {
            return Ok(None);
        }
        Ok(Some(Self {
            tables: PipelineTables {
                shaders: scene
                    .shaders
                    .iter()
                    .map(|(id, handle)| (*id, *handle))
                    .collect(),
                pipeline_layouts: scene
                    .pipeline_layouts
                    .iter()
                    .map(|(id, handle)| (*id, *handle))
                    .collect(),
                render_passes: scene
                    .render_passes
                    .iter()
                    .map(|(id, handle)| (*id, *handle))
                    .collect(),
                buffer_addresses: scene
                    .buffer_addresses
                    .iter()
                    .map(|(id, address)| (*id, *address))
                    .collect(),
                ycbcr_conversions: scene
                    .ycbcr_conversions
                    .iter()
                    .map(|(id, handle)| (*id, *handle))
                    .collect(),
                pipeline_binaries: scene
                    .pipeline_binaries
                    .iter()
                    .map(|(id, handle)| (*id, *handle))
                    .collect(),
            },
            graphics,
            compute,
            ray_tracing,
            data_graph,
            execution_graph,
        }))
    }

    pub fn is_empty(&self) -> bool {
        self.graphics.is_empty()
            && self.compute.is_empty()
            && self.ray_tracing.is_empty()
            && self.data_graph.is_empty()
            && self.execution_graph.is_empty()
    }
}

#[derive(Default)]
pub struct CompiledPipelines {
    pub graphics: std::collections::BTreeMap<ObjectId, vk::Pipeline>,
    pub compute: std::collections::BTreeMap<ObjectId, vk::Pipeline>,
    pub ray_tracing: std::collections::BTreeMap<ObjectId, vk::Pipeline>,
    pub data_graph: std::collections::BTreeMap<ObjectId, vk::Pipeline>,
    pub execution_graph: std::collections::BTreeMap<ObjectId, vk::Pipeline>,
}

#[derive(Clone, Copy)]
enum CompileTask {
    Graphics(usize),
    Compute(usize),
    RayTracing(usize),
    DataGraph(usize),
    ExecutionGraph(usize),
}

impl CompileTask {
    fn kind(self) -> usize {
        match self {
            Self::Graphics(_) => 0,
            Self::Compute(_) => 1,
            Self::RayTracing(_) => 2,
            Self::DataGraph(_) => 3,
            Self::ExecutionGraph(_) => 4,
        }
    }

    fn position(self) -> usize {
        match self {
            Self::Graphics(position)
            | Self::Compute(position)
            | Self::RayTracing(position)
            | Self::DataGraph(position)
            | Self::ExecutionGraph(position) => position,
        }
    }
}

struct CompileOutcome {
    kind: usize,
    position: usize,
    result: Result<vk::Pipeline, Error>,
}

fn depths(ids: &[ObjectId], libraries: &[Vec<ObjectId>]) -> Vec<u32> {
    fn visit(
        position: usize,
        libraries: &[Vec<ObjectId>],
        positions: &std::collections::HashMap<ObjectId, usize>,
        states: &mut [u8],
        depths: &mut [Option<u32>],
    ) -> u32 {
        match states[position] {
            2 => return depths[position].expect("resolved depth"),
            1 => return 0,
            _ => {}
        }
        states[position] = 1;
        let mut depth = 0u32;
        for library in &libraries[position] {
            let Some(dependency) = positions.get(library).copied() else {
                continue;
            };
            if dependency == position {
                continue;
            }
            depth = depth.max(visit(dependency, libraries, positions, states, depths) + 1);
        }
        states[position] = 2;
        depths[position] = Some(depth);
        depth
    }
    let positions: std::collections::HashMap<ObjectId, usize> = ids
        .iter()
        .enumerate()
        .map(|(position, id)| (*id, position))
        .collect();
    let mut states = vec![0u8; ids.len()];
    let mut resolved: Vec<Option<u32>> = vec![None; ids.len()];
    let mut depths = vec![0u32; ids.len()];
    for (position, depth) in depths.iter_mut().enumerate() {
        *depth = visit(position, libraries, &positions, &mut states, &mut resolved);
    }
    depths
}

fn schedule(inputs: &PipelineInputs) -> Vec<Vec<CompileTask>> {
    let mut waves: std::collections::BTreeMap<u32, Vec<CompileTask>> =
        std::collections::BTreeMap::new();
    for position in 0..inputs.compute.len() {
        waves
            .entry(0)
            .or_default()
            .push(CompileTask::Compute(position));
    }
    let graphics_ids: Vec<ObjectId> = inputs.graphics.iter().map(|(id, _)| *id).collect();
    let graphics_libraries: Vec<Vec<ObjectId>> = inputs
        .graphics
        .iter()
        .map(|(_, pipeline)| {
            let mut references = pipeline.libraries.clone();
            references.extend(pipeline.referenced_pipelines.iter().copied());
            references
        })
        .collect();
    for (position, depth) in depths(&graphics_ids, &graphics_libraries)
        .iter()
        .copied()
        .enumerate()
    {
        waves
            .entry(depth)
            .or_default()
            .push(CompileTask::Graphics(position));
    }
    let ray_tracing_ids: Vec<ObjectId> = inputs.ray_tracing.iter().map(|(id, _)| *id).collect();
    let ray_tracing_libraries: Vec<Vec<ObjectId>> = inputs
        .ray_tracing
        .iter()
        .map(|(_, pipeline)| pipeline.libraries.clone())
        .collect();
    for (position, depth) in depths(&ray_tracing_ids, &ray_tracing_libraries)
        .iter()
        .copied()
        .enumerate()
    {
        waves
            .entry(depth)
            .or_default()
            .push(CompileTask::RayTracing(position));
    }
    for position in 0..inputs.data_graph.len() {
        waves
            .entry(0)
            .or_default()
            .push(CompileTask::DataGraph(position));
    }
    let mut known_depths: std::collections::HashMap<ObjectId, u32> =
        std::collections::HashMap::new();
    for (id, _) in &inputs.compute {
        known_depths.insert(*id, 0);
    }
    for (position, (id, _)) in inputs.graphics.iter().enumerate() {
        let depth = depths(&graphics_ids, &graphics_libraries)[position];
        known_depths.insert(*id, depth);
    }
    let ray_depths = depths(&ray_tracing_ids, &ray_tracing_libraries);
    for (position, (id, _)) in inputs.ray_tracing.iter().enumerate() {
        known_depths.insert(*id, ray_depths[position]);
    }
    for (id, _) in &inputs.data_graph {
        known_depths.insert(*id, 0);
    }
    let mut execution_depths: std::collections::HashMap<ObjectId, u32> =
        std::collections::HashMap::new();
    fn execution_depth(
        id: ObjectId,
        inputs: &PipelineInputs,
        known: &std::collections::HashMap<ObjectId, u32>,
        resolved: &mut std::collections::HashMap<ObjectId, u32>,
        visiting: &mut std::collections::HashSet<ObjectId>,
    ) -> u32 {
        if let Some(depth) = resolved.get(&id) {
            return *depth;
        }
        if let Some(depth) = known.get(&id) {
            return *depth;
        }
        let Some((_, pipeline)) = inputs
            .execution_graph
            .iter()
            .find(|(entry, _)| *entry == id)
        else {
            return 0;
        };
        if !visiting.insert(id) {
            return 0;
        }
        let mut depth = 0;
        for library in &pipeline.libraries {
            let library_depth = execution_depth(*library, inputs, known, resolved, visiting) + 1;
            depth = depth.max(library_depth);
        }
        if let Some(base) = pipeline.base_pipeline {
            depth = depth.max(execution_depth(base, inputs, known, resolved, visiting) + 1);
        }
        visiting.remove(&id);
        resolved.insert(id, depth);
        depth
    }
    let mut visiting = std::collections::HashSet::new();
    for position in 0..inputs.execution_graph.len() {
        let id = inputs.execution_graph[position].0;
        let depth = execution_depth(
            id,
            inputs,
            &known_depths,
            &mut execution_depths,
            &mut visiting,
        );
        waves
            .entry(depth)
            .or_default()
            .push(CompileTask::ExecutionGraph(position));
    }
    waves.into_values().collect()
}

type Linked = std::collections::BTreeMap<ObjectId, vk::Pipeline>;

struct CompileShares<'a> {
    inputs: &'a PipelineInputs,
    target: &'a CompileTarget,
    graphics_linked: std::sync::RwLock<Linked>,
    ray_tracing_linked: std::sync::RwLock<Linked>,
    linked: std::sync::RwLock<Linked>,
}

impl CompileShares<'_> {
    fn compile(&self, task: CompileTask) -> Result<vk::Pipeline, Error> {
        match task {
            CompileTask::Graphics(position) => {
                let (id, pipeline) = &self.inputs.graphics[position];
                let linked = self
                    .graphics_linked
                    .read()
                    .expect("godray pipeline compilation graphics links lock")
                    .clone();
                compile_graphics(
                    &self.inputs.tables,
                    &linked,
                    self.target,
                    *id,
                    pipeline,
                    None,
                )
            }
            CompileTask::Compute(position) => {
                let (_, pipeline) = &self.inputs.compute[position];
                compile_compute(&self.inputs.tables, self.target, pipeline)
            }
            CompileTask::RayTracing(position) => {
                let (id, pipeline) = &self.inputs.ray_tracing[position];
                let linked = self
                    .ray_tracing_linked
                    .read()
                    .expect("godray pipeline compilation ray tracing links lock")
                    .clone();
                compile_ray_tracing(&self.inputs.tables, &linked, self.target, *id, pipeline)
            }
            CompileTask::DataGraph(position) => {
                let (_, pipeline) = &self.inputs.data_graph[position];
                compile_data_graph(&self.inputs.tables, self.target, pipeline)
            }
            CompileTask::ExecutionGraph(position) => {
                let (_, pipeline) = &self.inputs.execution_graph[position];
                let linked = self
                    .linked
                    .read()
                    .expect("godray pipeline compilation links lock")
                    .clone();
                compile_execution_graph(&self.inputs.tables, &linked, self.target, pipeline)
            }
        }
    }
}

fn run_wave(
    shares: &CompileShares,
    tasks: &[CompileTask],
    next: &std::sync::atomic::AtomicUsize,
    results: &std::sync::mpsc::Sender<CompileOutcome>,
) {
    loop {
        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(task) = tasks.get(index).copied() else {
            break;
        };
        let result = shares.compile(task);
        results
            .send(CompileOutcome {
                kind: task.kind(),
                position: task.position(),
                result,
            })
            .expect("godray pipeline compilation results channel is open");
    }
}

pub fn compile_pipelines(
    inputs: &PipelineInputs,
    target: &CompileTarget,
) -> Result<CompiledPipelines, Error> {
    let start = std::time::Instant::now();
    let waves = schedule(inputs);
    let total: usize = waves.iter().map(Vec::len).sum();
    crate::replay::trace(&format!(
        "pipeline compilation starts: {total} pipelines in {} waves",
        waves.len()
    ));
    let workers = std::thread::available_parallelism()
        .map(std::num::NonZero::get)
        .unwrap_or(1)
        .min(total)
        .max(1);
    let mut graphics: Vec<Option<Result<vk::Pipeline, Error>>> =
        (0..inputs.graphics.len()).map(|_| None).collect();
    let mut compute: Vec<Option<Result<vk::Pipeline, Error>>> =
        (0..inputs.compute.len()).map(|_| None).collect();
    let mut ray_tracing: Vec<Option<Result<vk::Pipeline, Error>>> =
        (0..inputs.ray_tracing.len()).map(|_| None).collect();
    let mut data_graph: Vec<Option<Result<vk::Pipeline, Error>>> =
        (0..inputs.data_graph.len()).map(|_| None).collect();
    let mut execution_graph: Vec<Option<Result<vk::Pipeline, Error>>> =
        (0..inputs.execution_graph.len()).map(|_| None).collect();
    let mut graphics_compiled: Linked = Linked::new();
    let mut ray_tracing_compiled: Linked = Linked::new();
    let mut all_compiled: Linked = Linked::new();
    let counters: Vec<std::sync::atomic::AtomicUsize> = waves
        .iter()
        .map(|_| std::sync::atomic::AtomicUsize::new(0))
        .collect();
    let (results_tx, results_rx) = std::sync::mpsc::channel::<CompileOutcome>();
    let shares = CompileShares {
        inputs,
        target,
        graphics_linked: std::sync::RwLock::new(Linked::new()),
        ray_tracing_linked: std::sync::RwLock::new(Linked::new()),
        linked: std::sync::RwLock::new(Linked::new()),
    };
    let barrier = std::sync::Barrier::new(workers);
    std::thread::scope(|scope| {
        let barrier = &barrier;
        let waves = &waves;
        let counters = &counters;
        let results_tx = &results_tx;
        let shares = &shares;
        for _ in 1..workers {
            std::thread::Builder::new()
                .name("godray pipeline compilation".to_owned())
                .spawn_scoped(scope, move || {
                    for (wave, tasks) in waves.iter().enumerate() {
                        run_wave(shares, tasks, &counters[wave], results_tx);
                        barrier.wait();
                    }
                })
                .expect("godray pipeline compilation worker spawns");
        }
        for (wave, tasks) in waves.iter().enumerate() {
            run_wave(shares, tasks, &counters[wave], results_tx);
            for _ in 0..tasks.len() {
                let outcome = results_rx
                    .recv()
                    .expect("godray pipeline compilation workers report every task");
                if let Ok(handle) = outcome.result {
                    match outcome.kind {
                        0 => {
                            graphics_compiled.insert(inputs.graphics[outcome.position].0, handle);
                            all_compiled.insert(inputs.graphics[outcome.position].0, handle);
                        }
                        1 => {
                            all_compiled.insert(inputs.compute[outcome.position].0, handle);
                        }
                        2 => {
                            ray_tracing_compiled
                                .insert(inputs.ray_tracing[outcome.position].0, handle);
                            all_compiled.insert(inputs.ray_tracing[outcome.position].0, handle);
                        }
                        3 => {
                            all_compiled.insert(inputs.data_graph[outcome.position].0, handle);
                        }
                        _ => {
                            all_compiled.insert(inputs.execution_graph[outcome.position].0, handle);
                        }
                    }
                }
                let slot = match outcome.kind {
                    0 => &mut graphics[outcome.position],
                    1 => &mut compute[outcome.position],
                    2 => &mut ray_tracing[outcome.position],
                    3 => &mut data_graph[outcome.position],
                    _ => &mut execution_graph[outcome.position],
                };
                *slot = Some(outcome.result);
            }
            crate::replay::trace(&format!(
                "pipeline compilation wave {wave} finished ({} tasks)",
                tasks.len()
            ));
            if wave + 1 < waves.len() {
                *shares
                    .graphics_linked
                    .write()
                    .expect("godray pipeline compilation graphics links lock") =
                    graphics_compiled.clone();
                *shares
                    .ray_tracing_linked
                    .write()
                    .expect("godray pipeline compilation ray tracing links lock") =
                    ray_tracing_compiled.clone();
                *shares
                    .linked
                    .write()
                    .expect("godray pipeline compilation links lock") = all_compiled.clone();
            }
            barrier.wait();
        }
    });
    crate::replay::trace(&format!(
        "compiled {total} pipelines in {}ms",
        start.elapsed().as_millis()
    ));
    for outcomes in [
        &mut graphics,
        &mut compute,
        &mut ray_tracing,
        &mut data_graph,
        &mut execution_graph,
    ] {
        for outcome in outcomes.iter_mut() {
            if matches!(outcome, Some(Err(_)))
                && let Some(Err(error)) = outcome.take()
            {
                return Err(error);
            }
        }
    }
    let mut compiled = CompiledPipelines::default();
    for (position, outcome) in graphics.iter().enumerate() {
        if let Some(Ok(handle)) = outcome {
            compiled
                .graphics
                .insert(inputs.graphics[position].0, *handle);
        }
    }
    for (position, outcome) in compute.iter().enumerate() {
        if let Some(Ok(handle)) = outcome {
            compiled.compute.insert(inputs.compute[position].0, *handle);
        }
    }
    for (position, outcome) in ray_tracing.iter().enumerate() {
        if let Some(Ok(handle)) = outcome {
            compiled
                .ray_tracing
                .insert(inputs.ray_tracing[position].0, *handle);
        }
    }
    for (position, outcome) in data_graph.iter().enumerate() {
        if let Some(Ok(handle)) = outcome {
            compiled
                .data_graph
                .insert(inputs.data_graph[position].0, *handle);
        }
    }
    for (position, outcome) in execution_graph.iter().enumerate() {
        if let Some(Ok(handle)) = outcome {
            compiled
                .execution_graph
                .insert(inputs.execution_graph[position].0, *handle);
        }
    }
    Ok(compiled)
}
impl Scene {
    pub fn adopt_pipelines(
        &mut self,
        compiled: &CompiledPipelines,
        capture: &Capture,
        federation: &Federation,
    ) -> Result<(), Error> {
        for (id, handle) in &compiled.graphics {
            self.graphics_pipelines.insert(*id, *handle);
        }
        for (id, handle) in &compiled.compute {
            self.compute_pipelines.insert(*id, *handle);
        }
        for (id, handle) in &compiled.ray_tracing {
            self.ray_tracing_pipelines.insert(*id, *handle);
        }
        for (id, handle) in &compiled.data_graph {
            self.data_graph_pipelines.insert(*id, *handle);
        }
        for (id, handle) in &compiled.execution_graph {
            self.execution_graph_pipelines.insert(*id, *handle);
        }
        for (id, handle) in &compiled.ray_tracing {
            let Some(entry) = capture.objects.get(*id) else {
                continue;
            };
            let Object::RayTracingPipeline(pipeline) = &entry.object else {
                continue;
            };
            let Some(captured) = capture.shader_group_handles(*id) else {
                continue;
            };
            let realm = self.owner(*id)?;
            if pipeline.is_library()
                && !pipeline_library_group_handles_supported(federation.realm(realm))
            {
                continue;
            }
            let group_count = godray_frame::raytracing::layout(capture, pipeline)
                .map_err(|error| Error::UnsupportedCapture(error.to_string()))?
                .groups
                .len();
            if group_count == 0 || captured.len() % group_count != 0 {
                return Err(Error::MissingShaderGroupHandles(*id));
            }
            let handle_size = captured.len() / group_count;
            let replay = ray_tracing_group_handles(
                self,
                *id,
                pipeline,
                *handle,
                group_count as u32,
                captured.len(),
            )?;
            if replay.len() != captured.len() {
                return Err(Error::MissingShaderGroupHandles(*id));
            }
            self.ray_tracing_handles.insert(
                *id,
                crate::object::RayTracingHandles {
                    captured,
                    replay,
                    handle_size,
                },
            );
        }
        Ok(())
    }

    pub fn create_set_layout(
        &mut self,
        context: &Context,
        id: ObjectId,
        layout: &DescriptorSetLayout,
    ) -> Result<(), Error> {
        if let Some(binding) = layout
            .bindings
            .iter()
            .find(|binding| crate::descriptor::descriptor_type(binding.descriptor_type).is_none())
        {
            return Err(Error::UnsupportedDescriptorType(binding.descriptor_type));
        }
        let immutable: Vec<Vec<vk::Sampler>> = layout
            .bindings
            .iter()
            .map(|binding| {
                binding
                    .immutable_samplers
                    .iter()
                    .map(|sampler| {
                        self.samplers
                            .get(sampler)
                            .copied()
                            .ok_or(Error::MissingObject(sampler.raw()))
                    })
                    .collect()
            })
            .collect::<Result<_, Error>>()?;
        let bindings: Vec<vk::DescriptorSetLayoutBinding> = layout
            .bindings
            .iter()
            .zip(immutable.iter())
            .map(|(binding, samplers)| {
                let binding = vk::DescriptorSetLayoutBinding::default()
                    .binding(binding.binding)
                    .descriptor_type(vk::DescriptorType::from_raw(binding.descriptor_type as i32))
                    .descriptor_count(binding.count)
                    .stage_flags(raw_stage_flags(binding.stages));
                if samplers.is_empty() {
                    binding
                } else {
                    binding.immutable_samplers(samplers)
                }
            })
            .collect();
        let mutable_types: Vec<Vec<vk::DescriptorType>> = layout
            .bindings
            .iter()
            .map(|binding| {
                binding
                    .mutable_types
                    .iter()
                    .map(|raw| vk::DescriptorType::from_raw(*raw as i32))
                    .collect()
            })
            .collect();
        let mutable_lists: Vec<vk::MutableDescriptorTypeListEXT> = mutable_types
            .iter()
            .map(|types| {
                vk::MutableDescriptorTypeListEXT::default().descriptor_types(types.as_slice())
            })
            .collect();
        let mut mutable_info = vk::MutableDescriptorTypeCreateInfoEXT::default()
            .mutable_descriptor_type_lists(&mutable_lists);
        let binding_flags: Vec<vk::DescriptorBindingFlags> = layout
            .bindings
            .iter()
            .map(|binding| vk::DescriptorBindingFlags::from_raw(binding.flags))
            .collect();
        let mut flag_info =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&binding_flags);
        let descriptor_buffer_only = vk::DescriptorSetLayoutCreateFlags::DESCRIPTOR_BUFFER_EXT
            .as_raw()
            | vk::DescriptorSetLayoutCreateFlags::EMBEDDED_IMMUTABLE_SAMPLERS_EXT.as_raw();
        let flags =
            vk::DescriptorSetLayoutCreateFlags::from_raw(layout.flags & !descriptor_buffer_only);
        let mut info = vk::DescriptorSetLayoutCreateInfo::default()
            .flags(flags)
            .bindings(&bindings);
        if layout
            .bindings
            .iter()
            .any(|binding| !binding.mutable_types.is_empty())
        {
            info = info.push_next(&mut mutable_info);
        }
        if binding_flags.iter().any(|flag| !flag.is_empty()) {
            info = info.push_next(&mut flag_info);
        }
        let handle = check("vkCreateDescriptorSetLayout", unsafe {
            context.device.create_descriptor_set_layout(&info, None)
        })?;
        self.set_layouts.insert(id, handle);
        Ok(())
    }

    pub fn create_pipeline_layout(
        &mut self,
        context: &Context,
        id: ObjectId,
        layout: &PipelineLayout,
    ) -> Result<(), Error> {
        let set_layouts: Vec<vk::DescriptorSetLayout> = layout
            .set_layouts
            .iter()
            .map(|set| {
                self.set_layouts
                    .get(set)
                    .copied()
                    .ok_or(Error::MissingObject(set.raw()))
            })
            .collect::<Result<_, _>>()?;
        let ranges: Vec<vk::PushConstantRange> = layout
            .push_constants_with_overdraw_tag()
            .iter()
            .map(|range| {
                vk::PushConstantRange::default()
                    .stage_flags(raw_stage_flags(range.stages))
                    .offset(range.offset)
                    .size(range.size)
            })
            .collect();
        let info = vk::PipelineLayoutCreateInfo::default()
            .flags(vk::PipelineLayoutCreateFlags::from_raw(layout.flags))
            .set_layouts(&set_layouts)
            .push_constant_ranges(&ranges);
        let handle = check("vkCreatePipelineLayout", unsafe {
            context.device.create_pipeline_layout(&info, None)
        })?;
        self.pipeline_layouts.insert(id, handle);
        Ok(())
    }

    pub(crate) fn tables_view(&self) -> PipelineTables {
        PipelineTables {
            shaders: self
                .shaders
                .iter()
                .map(|(id, handle)| (*id, *handle))
                .collect(),
            pipeline_layouts: self
                .pipeline_layouts
                .iter()
                .map(|(id, handle)| (*id, *handle))
                .collect(),
            render_passes: self
                .render_passes
                .iter()
                .map(|(id, handle)| (*id, *handle))
                .collect(),
            buffer_addresses: self
                .buffer_addresses
                .iter()
                .map(|(id, address)| (*id, *address))
                .collect(),
            ycbcr_conversions: self
                .ycbcr_conversions
                .iter()
                .map(|(id, handle)| (*id, *handle))
                .collect(),
            pipeline_binaries: self
                .pipeline_binaries
                .iter()
                .map(|(id, handle)| (*id, *handle))
                .collect(),
        }
    }

    pub fn create_graphics_pipeline(
        &mut self,
        context: &Context,
        id: ObjectId,
        pipeline: &GraphicsPipeline,
    ) -> Result<(), Error> {
        let tables = self.tables_view();
        let linked = self
            .graphics_pipelines
            .iter()
            .map(|(id, handle)| (*id, *handle))
            .collect();
        let handle = compile_graphics(
            &tables,
            &linked,
            &CompileTarget::of(context),
            id,
            pipeline,
            None,
        )?;
        self.graphics_pipelines.insert(id, handle);
        Ok(())
    }

    pub fn create_compute_pipeline(
        &mut self,
        context: &Context,
        id: ObjectId,
        pipeline: &godray_model::vulkan::ComputePipeline,
    ) -> Result<(), Error> {
        let tables = self.tables_view();
        let handle = compile_compute(&tables, &CompileTarget::of(context), pipeline)?;
        self.compute_pipelines.insert(id, handle);
        Ok(())
    }

    pub fn create_ray_tracing_pipeline(
        &mut self,
        context: &Context,
        id: ObjectId,
        pipeline: &godray_model::vulkan::RayTracingPipeline,
        captured: &[u8],
    ) -> Result<(), Error> {
        let query_handles =
            !pipeline.is_library() || pipeline_library_group_handles_supported(context);
        if !query_handles {
            let tables = self.tables_view();
            let linked = self
                .ray_tracing_pipelines
                .iter()
                .map(|(id, handle)| (*id, *handle))
                .collect();
            let handle =
                compile_ray_tracing(&tables, &linked, &CompileTarget::of(context), id, pipeline)?;
            self.ray_tracing_pipelines.insert(id, handle);
            return Ok(());
        }
        let group_count = pipeline.groups.len();
        if group_count == 0 || captured.is_empty() || !captured.len().is_multiple_of(group_count) {
            return Err(Error::MissingShaderGroupHandles(id));
        }
        let handle_size = captured.len() / group_count;
        let tables = self.tables_view();
        let linked = self
            .ray_tracing_pipelines
            .iter()
            .map(|(id, handle)| (*id, *handle))
            .collect();
        let handle =
            compile_ray_tracing(&tables, &linked, &CompileTarget::of(context), id, pipeline)?;
        let replay = match ray_tracing_group_handles(
            self,
            id,
            pipeline,
            handle,
            group_count as u32,
            captured.len(),
        ) {
            Ok(replay) => replay,
            Err(error) => {
                unsafe { context.device.destroy_pipeline(handle, None) };
                return Err(error);
            }
        };
        if replay.len() != captured.len() {
            unsafe { context.device.destroy_pipeline(handle, None) };
            return Err(Error::MissingShaderGroupHandles(id));
        }
        self.ray_tracing_pipelines.insert(id, handle);
        self.ray_tracing_handles.insert(
            id,
            crate::object::RayTracingHandles {
                captured: captured.to_vec(),
                replay,
                handle_size,
            },
        );
        Ok(())
    }

    pub fn create_graphics_pipeline_variant(
        &mut self,
        context: &Context,
        capture: &godray_frame::Capture,
        id: ObjectId,
        variant: godray_frame::history::VariantKind,
    ) -> Result<Option<vk::Pipeline>, Error> {
        if let Some(handle) = self.graphics_pipeline_variants.get(&(id, variant)) {
            return Ok(Some(*handle));
        }
        let Some(entry) = capture.objects.get(id) else {
            return Err(Error::MissingObject(id.raw()));
        };
        let Object::GraphicsPipeline(pipeline) = &entry.object else {
            return Err(Error::MissingObject(id.raw()));
        };
        let state = match variant {
            godray_frame::history::VariantKind::DepthTestDisabled
            | godray_frame::history::VariantKind::StencilTestDisabled => {
                pipeline_state::DEPTH_STENCIL
            }
            godray_frame::history::VariantKind::CullingDisabled
            | godray_frame::history::VariantKind::RasterizerDiscardDisabled => {
                pipeline_state::RASTERIZATION
            }
            godray_frame::history::VariantKind::WriteMaskDisabled { .. }
            | godray_frame::history::VariantKind::BlendDisabled { .. } => {
                pipeline_state::COLOR_BLEND
            }
        };
        if !pipeline.has_state(state) {
            return Ok(None);
        }
        let tables = self.tables_view();
        let linked = self
            .graphics_pipelines
            .iter()
            .map(|(id, handle)| (*id, *handle))
            .collect();
        let handle = compile_graphics(
            &tables,
            &linked,
            &CompileTarget::of(context),
            id,
            pipeline,
            Some(variant),
        )?;
        self.graphics_pipeline_variants
            .insert((id, variant), handle);
        Ok(Some(handle))
    }
}

fn pipeline_layout(tables: &PipelineTables, layout: ObjectId) -> Result<vk::PipelineLayout, Error> {
    if layout.is_none() {
        return Ok(vk::PipelineLayout::null());
    }
    tables
        .pipeline_layouts
        .get(&layout)
        .copied()
        .ok_or(Error::MissingObject(layout.raw()))
}

pub(crate) fn compile_graphics(
    tables: &PipelineTables,
    linked: &std::collections::BTreeMap<ObjectId, vk::Pipeline>,
    target: &CompileTarget,
    id: ObjectId,
    pipeline: &GraphicsPipeline,
    variant: Option<godray_frame::history::VariantKind>,
) -> Result<vk::Pipeline, Error> {
    if pipeline.stages.is_empty() && !pipeline.links_libraries() && !pipeline.is_library() {
        return Err(Error::MissingShaderStages(id));
    }
    let overridden_pipeline = (!target.state_override.is_empty()).then(|| {
        let mut overridden = pipeline.clone();
        overridden.apply_state_override(&target.state_override);
        overridden
    });
    let pipeline = overridden_pipeline.as_ref().unwrap_or(pipeline);
    let binary_pipeline = !pipeline.binaries.is_empty();
    let entry_points: Vec<CString> = pipeline
        .stages
        .iter()
        .map(|stage| c_string(&stage.entry_point))
        .collect::<Result<_, Error>>()?;
    let specializations: Vec<SpecializationBuild> = pipeline
        .stages
        .iter()
        .map(SpecializationBuild::from)
        .collect();
    let specialization_infos: Vec<Option<vk::SpecializationInfo<'_>>> = specializations
        .iter()
        .map(SpecializationBuild::info)
        .collect();
    let mapping_builds: Vec<Option<crate::mapping::MappingBuild>> = if binary_pipeline {
        (0..pipeline.stages.len()).map(|_| None).collect()
    } else {
        pipeline
            .stages
            .iter()
            .map(|stage| {
                crate::mapping::MappingBuild::build(
                    &stage.mappings,
                    &tables.ycbcr_conversions,
                    target.has_extension("VK_EXT_border_color_swizzle"),
                )
            })
            .collect::<Result<_, Error>>()?
    };
    let mut stage_robustness: Vec<Option<vk::PipelineRobustnessCreateInfoEXT<'static>>> = pipeline
        .stages
        .iter()
        .map(|stage| {
            if target.supports_robustness() {
                stage.robustness.as_ref().map(robustness_info)
            } else {
                None
            }
        })
        .collect();
    let stages: Vec<vk::PipelineShaderStageCreateInfo> = pipeline
        .stages
        .iter()
        .zip(entry_points.iter())
        .zip(specialization_infos.iter())
        .zip(mapping_builds.iter())
        .zip(stage_robustness.iter_mut())
        .map(
            |((((stage, entry), specialization), mapping), robustness)| {
                let module = if binary_pipeline && stage.module.is_none() {
                    vk::ShaderModule::null()
                } else {
                    tables
                        .shaders
                        .get(&stage.module)
                        .copied()
                        .ok_or(Error::MissingObject(stage.module.raw()))?
                };
                let mut info = vk::PipelineShaderStageCreateInfo::default()
                    .stage(raw_stage_flags(stage.stage))
                    .module(module)
                    .name(entry.as_c_str());
                if let Some(specialization) = specialization.as_ref() {
                    info = info.specialization_info(specialization);
                }
                let mut next = mapping
                    .as_ref()
                    .map_or(std::ptr::null(), crate::mapping::MappingBuild::as_ptr);
                if let Some(node) = robustness.as_mut() {
                    node.p_next = next;
                    next = std::ptr::from_ref(&*node).cast();
                }
                info.p_next = next;
                Ok(info)
            },
        )
        .collect::<Result<_, Error>>()?;
    let mut group_entry_points: Vec<Vec<CString>> =
        Vec::with_capacity(pipeline.shader_groups.len());
    let mut group_specializations: Vec<Vec<SpecializationBuild>> =
        Vec::with_capacity(pipeline.shader_groups.len());
    for group in &pipeline.shader_groups {
        group_entry_points.push(
            group
                .stages
                .iter()
                .map(|stage| c_string(&stage.entry_point))
                .collect::<Result<Vec<_>, _>>()?,
        );
        group_specializations.push(group.stages.iter().map(SpecializationBuild::from).collect());
    }
    let group_specialization_infos: Vec<Vec<Option<vk::SpecializationInfo<'_>>>> =
        group_specializations
            .iter()
            .map(|group| group.iter().map(SpecializationBuild::info).collect())
            .collect();
    let group_mappings: Vec<Vec<Option<crate::mapping::MappingBuild>>> = if binary_pipeline {
        pipeline
            .shader_groups
            .iter()
            .map(|group| (0..group.stages.len()).map(|_| None).collect())
            .collect()
    } else {
        pipeline
            .shader_groups
            .iter()
            .map(|group| {
                group
                    .stages
                    .iter()
                    .map(|stage| {
                        crate::mapping::MappingBuild::build(
                            &stage.mappings,
                            &tables.ycbcr_conversions,
                            target.has_extension("VK_EXT_border_color_swizzle"),
                        )
                    })
                    .collect::<Result<_, Error>>()
            })
            .collect::<Result<_, Error>>()?
    };
    let mut group_robustness: Vec<Vec<Option<vk::PipelineRobustnessCreateInfoEXT<'static>>>> =
        pipeline
            .shader_groups
            .iter()
            .map(|group| {
                group
                    .stages
                    .iter()
                    .map(|stage| {
                        if target.supports_robustness() {
                            stage.robustness.as_ref().map(robustness_info)
                        } else {
                            None
                        }
                    })
                    .collect()
            })
            .collect();
    let mut group_stages: Vec<Vec<vk::PipelineShaderStageCreateInfo>> =
        Vec::with_capacity(pipeline.shader_groups.len());
    for (index, group) in pipeline.shader_groups.iter().enumerate() {
        let entries = &group_entry_points[index];
        let specializations = &group_specialization_infos[index];
        let mappings = &group_mappings[index];
        let robustness = &mut group_robustness[index];
        let stages = group
            .stages
            .iter()
            .zip(entries.iter())
            .zip(specializations.iter())
            .zip(mappings.iter())
            .zip(robustness.iter_mut())
            .map(
                |((((stage, entry), specialization), mapping), robustness)| {
                    let module = if binary_pipeline && stage.module.is_none() {
                        vk::ShaderModule::null()
                    } else {
                        tables
                            .shaders
                            .get(&stage.module)
                            .copied()
                            .ok_or(Error::MissingObject(stage.module.raw()))?
                    };
                    let mut info = vk::PipelineShaderStageCreateInfo::default()
                        .stage(raw_stage_flags(stage.stage))
                        .module(module)
                        .name(entry.as_c_str());
                    if let Some(specialization) = specialization.as_ref() {
                        info = info.specialization_info(specialization);
                    }
                    let mut next = mapping
                        .as_ref()
                        .map_or(std::ptr::null(), crate::mapping::MappingBuild::as_ptr);
                    if let Some(node) = robustness.as_mut() {
                        node.p_next = next;
                        next = std::ptr::from_ref(&*node).cast();
                    }
                    info.p_next = next;
                    Ok(info)
                },
            )
            .collect::<Result<Vec<_>, Error>>()?;
        group_stages.push(stages);
    }
    let group_count = pipeline.shader_groups.len();
    let mut group_bindings: Vec<Vec<vk::VertexInputBindingDescription>> =
        Vec::with_capacity(group_count);
    let mut group_attributes: Vec<Vec<vk::VertexInputAttributeDescription>> =
        Vec::with_capacity(group_count);
    let mut group_divisors: Vec<Vec<vk::VertexInputBindingDivisorDescriptionKHR>> =
        Vec::with_capacity(group_count);
    let mut group_divisor_states: Vec<Option<vk::PipelineVertexInputDivisorStateCreateInfoKHR>> =
        Vec::with_capacity(group_count);
    let mut group_inputs: Vec<Option<vk::PipelineVertexInputStateCreateInfo>> =
        Vec::with_capacity(group_count);
    for group in &pipeline.shader_groups {
        let Some(bindings) = group.vertex_bindings.as_ref() else {
            group_bindings.push(Vec::new());
            group_attributes.push(Vec::new());
            group_divisors.push(Vec::new());
            group_divisor_states.push(None);
            group_inputs.push(None);
            continue;
        };
        let attributes = group
            .vertex_attributes
            .as_ref()
            .ok_or(Error::UnsupportedCommand(
                "shader group vertex bindings without attributes",
            ))?;
        group_bindings.push(
            bindings
                .iter()
                .map(|binding| {
                    vk::VertexInputBindingDescription::default()
                        .binding(binding.binding)
                        .stride(binding.stride)
                        .input_rate(vk::VertexInputRate::from_raw(binding.input_rate as i32))
                })
                .collect(),
        );
        group_attributes.push(
            attributes
                .iter()
                .map(|attribute| {
                    vk::VertexInputAttributeDescription::default()
                        .location(attribute.location)
                        .binding(attribute.binding)
                        .format(vk::Format::from_raw(attribute.format as i32))
                        .offset(attribute.offset)
                })
                .collect(),
        );
        group_divisors.push(
            bindings
                .iter()
                .filter(|binding| binding.divisor != 1)
                .map(|binding| vk::VertexInputBindingDivisorDescriptionKHR {
                    binding: binding.binding,
                    divisor: binding.divisor,
                })
                .collect(),
        );
        group_divisor_states.push(None);
        group_inputs.push(None);
    }
    for index in 0..group_count {
        if pipeline.shader_groups[index].vertex_bindings.is_none() {
            continue;
        }
        let mut info = vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(group_bindings[index].as_slice())
            .vertex_attribute_descriptions(group_attributes[index].as_slice());
        if !group_divisors[index].is_empty() {
            group_divisor_states[index] = Some(
                vk::PipelineVertexInputDivisorStateCreateInfoKHR::default()
                    .vertex_binding_divisors(group_divisors[index].as_slice()),
            );
            info.p_next = group_divisor_states[index]
                .as_ref()
                .map(|state| state as *const vk::PipelineVertexInputDivisorStateCreateInfoKHR)
                .unwrap_or(std::ptr::null())
                .cast();
        }
        group_inputs[index] = Some(info);
    }
    let mut group_tessellations: Vec<Option<vk::PipelineTessellationStateCreateInfo>> = pipeline
        .shader_groups
        .iter()
        .map(|group| {
            group.patch_control_points.map(|points| {
                vk::PipelineTessellationStateCreateInfo::default()
                    .patch_control_points(points.max(1))
            })
        })
        .collect();
    let referenced_pipelines: Vec<vk::Pipeline> = pipeline
        .referenced_pipelines
        .iter()
        .map(|pipeline| {
            linked
                .get(pipeline)
                .copied()
                .ok_or(Error::MissingObject(pipeline.raw()))
        })
        .collect::<Result<_, _>>()?;
    let bindings: Vec<vk::VertexInputBindingDescription> = pipeline
        .vertex_bindings
        .iter()
        .map(|binding| {
            vk::VertexInputBindingDescription::default()
                .binding(binding.binding)
                .stride(binding.stride)
                .input_rate(vk::VertexInputRate::from_raw(binding.input_rate as i32))
        })
        .collect();
    let attributes: Vec<vk::VertexInputAttributeDescription> = pipeline
        .vertex_attributes
        .iter()
        .map(|attribute| {
            vk::VertexInputAttributeDescription::default()
                .location(attribute.location)
                .binding(attribute.binding)
                .format(vk::Format::from_raw(attribute.format as i32))
                .offset(attribute.offset)
        })
        .collect();
    let divisors: Vec<vk::VertexInputBindingDivisorDescriptionKHR> = pipeline
        .vertex_bindings
        .iter()
        .filter(|binding| binding.divisor != 1)
        .map(|binding| vk::VertexInputBindingDivisorDescriptionKHR {
            binding: binding.binding,
            divisor: binding.divisor,
        })
        .collect();
    let mut divisor_state = vk::PipelineVertexInputDivisorStateCreateInfoKHR::default()
        .vertex_binding_divisors(&divisors);
    let mut vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(&bindings)
        .vertex_attribute_descriptions(&attributes);
    if !divisors.is_empty() {
        vertex_input = vertex_input.push_next(&mut divisor_state);
    }
    let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::from_raw(pipeline.topology as i32))
        .primitive_restart_enable(pipeline.primitive_restart);
    let mut domain_origin = (pipeline.tessellation_domain_origin != 0).then(|| {
        vk::PipelineTessellationDomainOriginStateCreateInfo::default().domain_origin(
            vk::TessellationDomainOrigin::from_raw(pipeline.tessellation_domain_origin as i32),
        )
    });
    let tessellation = tessellated(pipeline).then(|| {
        let mut state = vk::PipelineTessellationStateCreateInfo::default()
            .patch_control_points(pipeline.patch_control_points.max(1));
        if let Some(node) = domain_origin.as_mut() {
            state = state.push_next(node);
        }
        state
    });
    if group_count > 0 {
        if group_inputs[0].is_none() && pipeline.has_state(pipeline_state::VERTEX_INPUT) {
            group_inputs[0] = Some(vertex_input);
        }
        if group_tessellations[0].is_none() {
            group_tessellations[0] = tessellation;
        }
    }
    let shader_group_infos: Vec<vk::GraphicsShaderGroupCreateInfoNV> = group_stages
        .iter()
        .enumerate()
        .map(|(index, stages)| {
            let mut info = vk::GraphicsShaderGroupCreateInfoNV::default().stages(stages);
            if let Some(input) = group_inputs[index].as_ref() {
                info = info.vertex_input_state(input);
            }
            if let Some(tessellation) = group_tessellations[index].as_ref() {
                info = info.tessellation_state(tessellation);
            }
            info
        })
        .collect();
    let viewports: Vec<vk::Viewport> = if pipeline.viewports.is_empty() {
        if pipeline
            .dynamic_states
            .contains(&DYNAMIC_VIEWPORT_WITH_COUNT)
        {
            Vec::new()
        } else {
            vec![vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
                min_depth: 0.0,
                max_depth: 1.0,
            }]
        }
    } else {
        pipeline
            .viewports
            .iter()
            .map(|viewport| vk::Viewport {
                x: viewport.x,
                y: viewport.y,
                width: viewport.width,
                height: viewport.height,
                min_depth: viewport.min_depth,
                max_depth: viewport.max_depth,
            })
            .collect()
    };
    let scissors: Vec<vk::Rect2D> = if pipeline.scissors.is_empty() {
        if pipeline
            .dynamic_states
            .contains(&DYNAMIC_SCISSOR_WITH_COUNT)
        {
            Vec::new()
        } else {
            vec![vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: vk::Extent2D {
                    width: 1,
                    height: 1,
                },
            }]
        }
    } else {
        pipeline
            .scissors
            .iter()
            .map(|scissor| vk::Rect2D {
                offset: vk::Offset2D {
                    x: scissor.offset[0],
                    y: scissor.offset[1],
                },
                extent: vk::Extent2D {
                    width: scissor.extent[0],
                    height: scissor.extent[1],
                },
            })
            .collect()
    };
    let mut viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewports(&viewports)
        .scissors(&scissors);
    let scaling_tables: Vec<vk::ViewportWScalingNV> = pipeline
        .viewport_w_scaling
        .as_ref()
        .map(|scaling| {
            scaling
                .scalings
                .iter()
                .map(|entry| vk::ViewportWScalingNV {
                    xcoeff: entry.xcoeff,
                    ycoeff: entry.ycoeff,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut viewport_w_scaling = pipeline.viewport_w_scaling.as_ref().map(|scaling| {
        vk::PipelineViewportWScalingStateCreateInfoNV::default()
            .viewport_w_scaling_enable(scaling.enable)
            .viewport_w_scalings(&scaling_tables)
    });
    let order_locations: Vec<Vec<vk::CoarseSampleLocationNV>> = pipeline
        .coarse_sample_order
        .as_ref()
        .map(|order| {
            order
                .customs
                .iter()
                .map(|custom| {
                    custom
                        .locations
                        .iter()
                        .map(|location| vk::CoarseSampleLocationNV {
                            pixel_x: location.pixel_x,
                            pixel_y: location.pixel_y,
                            sample: location.sample,
                        })
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default();
    let order_customs: Vec<vk::CoarseSampleOrderCustomNV<'_>> = pipeline
        .coarse_sample_order
        .as_ref()
        .map(|order| {
            order
                .customs
                .iter()
                .zip(order_locations.iter())
                .map(|(custom, locations)| vk::CoarseSampleOrderCustomNV {
                    shading_rate: vk::ShadingRatePaletteEntryNV::from_raw(
                        custom.shading_rate as i32,
                    ),
                    sample_count: custom.sample_count,
                    sample_location_count: locations.len() as u32,
                    p_sample_locations: locations.as_ptr(),
                    _marker: std::marker::PhantomData,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut coarse_sample_order = pipeline.coarse_sample_order.as_ref().map(|order| {
        vk::PipelineViewportCoarseSampleOrderStateCreateInfoNV::default()
            .sample_order_type(vk::CoarseSampleOrderTypeNV::from_raw(
                order.order_type as i32,
            ))
            .custom_sample_orders(&order_customs)
    });
    let depth_clamp_range = pipeline
        .depth_clamp_control
        .and_then(|control| control.range)
        .map(|range| crate::address::DepthClampRange {
            min: range[0],
            max: range[1],
        });
    let mut depth_clamp_control = pipeline.depth_clamp_control.map(|control| {
        crate::address::PipelineViewportDepthClampControlCreateInfo {
            s_type:
                crate::address::STRUCTURE_TYPE_PIPELINE_VIEWPORT_DEPTH_CLAMP_CONTROL_CREATE_INFO,
            p_next: std::ptr::null(),
            depth_clamp_mode: control.mode as i32,
            p_depth_clamp_range: depth_clamp_range
                .as_ref()
                .map_or(std::ptr::null(), |range| range as *const _),
        }
    });
    let swizzle_tables: Vec<vk::ViewportSwizzleNV> = pipeline
        .viewport_swizzle
        .as_ref()
        .map(|swizzle| {
            swizzle
                .swizzles
                .iter()
                .map(|entry| vk::ViewportSwizzleNV {
                    x: vk::ViewportCoordinateSwizzleNV::from_raw(entry.x as i32),
                    y: vk::ViewportCoordinateSwizzleNV::from_raw(entry.y as i32),
                    z: vk::ViewportCoordinateSwizzleNV::from_raw(entry.z as i32),
                    w: vk::ViewportCoordinateSwizzleNV::from_raw(entry.w as i32),
                })
                .collect()
        })
        .unwrap_or_default();
    let mut viewport_swizzle = pipeline.viewport_swizzle.as_ref().map(|_| {
        vk::PipelineViewportSwizzleStateCreateInfoNV::default().viewport_swizzles(&swizzle_tables)
    });
    let palette_tables: Vec<Vec<vk::ShadingRatePaletteEntryNV>> = pipeline
        .shading_rate_image
        .as_ref()
        .map(|image| {
            image
                .palettes
                .iter()
                .map(|palette| {
                    palette
                        .entries
                        .iter()
                        .map(|entry| vk::ShadingRatePaletteEntryNV::from_raw(*entry as i32))
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default();
    let palette_values: Vec<vk::ShadingRatePaletteNV<'_>> = palette_tables
        .iter()
        .map(|entries| vk::ShadingRatePaletteNV {
            shading_rate_palette_entry_count: entries.len() as u32,
            p_shading_rate_palette_entries: entries.as_ptr(),
            _marker: std::marker::PhantomData,
        })
        .collect();
    let mut shading_rate_image = pipeline.shading_rate_image.as_ref().map(|image| {
        vk::PipelineViewportShadingRateImageStateCreateInfoNV::default()
            .shading_rate_image_enable(image.enable)
            .shading_rate_palettes(&palette_values)
    });
    viewport.p_next = chain_nodes(&mut [
        viewport_w_scaling
            .as_mut()
            .map(|node| std::ptr::from_mut(node).cast()),
        coarse_sample_order
            .as_mut()
            .map(|node| std::ptr::from_mut(node).cast()),
        depth_clamp_control
            .as_mut()
            .map(|node| std::ptr::from_mut(node).cast()),
        viewport_swizzle
            .as_mut()
            .map(|node| std::ptr::from_mut(node).cast()),
        shading_rate_image
            .as_mut()
            .map(|node| std::ptr::from_mut(node).cast()),
    ]);
    let mut provoking = vk::PipelineRasterizationProvokingVertexStateCreateInfoEXT::default()
        .provoking_vertex_mode(vk::ProvokingVertexModeEXT::from_raw(
            pipeline.provoking_vertex_mode as i32,
        ));
    let mut line_state = vk::PipelineRasterizationLineStateCreateInfoKHR::default()
        .line_rasterization_mode(vk::LineRasterizationModeKHR::from_raw(
            pipeline.line_rasterization_mode as i32,
        ))
        .stippled_line_enable(pipeline.line_stipple_enable)
        .line_stipple_factor(pipeline.line_stipple_factor.max(1))
        .line_stipple_pattern(pipeline.line_stipple_pattern as u16);
    let mut rasterization = vk::PipelineRasterizationStateCreateInfo::default()
        .depth_clamp_enable(pipeline.depth_clamp)
        .rasterizer_discard_enable(pipeline.rasterizer_discard)
        .polygon_mode(vk::PolygonMode::from_raw(pipeline.polygon_mode as i32))
        .cull_mode(vk::CullModeFlags::from_raw(pipeline.cull_mode))
        .front_face(vk::FrontFace::from_raw(pipeline.front_face as i32))
        .depth_bias_enable(pipeline.depth_bias_enable)
        .depth_bias_constant_factor(pipeline.depth_bias[0])
        .depth_bias_clamp(pipeline.depth_bias[1])
        .depth_bias_slope_factor(pipeline.depth_bias[2])
        .line_width(pipeline.line_width);
    let mut conservative = pipeline.conservative.map(|conservative| {
        vk::PipelineRasterizationConservativeStateCreateInfoEXT::default()
            .conservative_rasterization_mode(vk::ConservativeRasterizationModeEXT::from_raw(
                conservative.mode as i32,
            ))
            .extra_primitive_overestimation_size(conservative.overestimation)
    });
    let mut depth_clip = pipeline.depth_clip_enable.map(|enabled| {
        vk::PipelineRasterizationDepthClipStateCreateInfoEXT::default().depth_clip_enable(enabled)
    });
    let mut rasterization_stream = pipeline.rasterization_stream.map(|stream| {
        vk::PipelineRasterizationStateStreamCreateInfoEXT::default().rasterization_stream(stream)
    });
    let mut depth_bias_representation = pipeline
        .depth_bias_representation
        .filter(|_| target.has_extension("VK_EXT_depth_bias_control"))
        .map(|representation| {
            vk::DepthBiasRepresentationInfoEXT::default()
                .depth_bias_representation(vk::DepthBiasRepresentationEXT::from_raw(
                    representation.representation as i32,
                ))
                .depth_bias_exact(representation.exact)
        });
    if let Some(representation) = depth_bias_representation.as_mut() {
        rasterization = rasterization.push_next(representation);
    }
    if let Some(conservative) = conservative.as_mut() {
        rasterization = rasterization.push_next(conservative);
    }
    if let Some(depth_clip) = depth_clip.as_mut() {
        rasterization = rasterization.push_next(depth_clip);
    }
    if let Some(rasterization_stream) = rasterization_stream.as_mut() {
        rasterization = rasterization.push_next(rasterization_stream);
    }
    if pipeline.provoking_vertex_mode != 0 {
        rasterization = rasterization.push_next(&mut provoking);
    }
    if pipeline.line_rasterization_mode != 0
        || pipeline.line_stipple_enable
        || pipeline.line_stipple_factor > 1
        || pipeline.line_stipple_pattern != 0
    {
        rasterization = rasterization.push_next(&mut line_state);
    }
    let mut multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::from_raw(pipeline.samples))
        .sample_shading_enable(pipeline.sample_shading)
        .min_sample_shading(pipeline.min_sample_shading)
        .sample_mask(&pipeline.sample_mask)
        .alpha_to_coverage_enable(pipeline.alpha_to_coverage)
        .alpha_to_one_enable(pipeline.alpha_to_one);
    let coverage = pipeline.coverage.as_ref();
    let mut coverage_modulation = coverage.map(|coverage| {
        vk::PipelineCoverageModulationStateCreateInfoNV::default()
            .coverage_modulation_mode(vk::CoverageModulationModeNV::from_raw(
                coverage.modulation_mode as i32,
            ))
            .coverage_modulation_table_enable(coverage.modulation_table_enable)
            .coverage_modulation_table(&coverage.modulation_table)
    });
    let mut coverage_reduction = coverage.map(|coverage| {
        vk::PipelineCoverageReductionStateCreateInfoNV::default().coverage_reduction_mode(
            vk::CoverageReductionModeNV::from_raw(coverage.reduction_mode as i32),
        )
    });
    let mut coverage_to_color = pipeline.coverage_to_color.map(|coverage| {
        vk::PipelineCoverageToColorStateCreateInfoNV::default()
            .coverage_to_color_enable(coverage.enable)
            .coverage_to_color_location(coverage.location)
    });
    multisample.p_next = chain_nodes(&mut [
        coverage_modulation
            .as_mut()
            .map(|node| std::ptr::from_mut(node).cast()),
        coverage_reduction
            .as_mut()
            .map(|node| std::ptr::from_mut(node).cast()),
        coverage_to_color
            .as_mut()
            .map(|node| std::ptr::from_mut(node).cast()),
    ]);
    let mut depth_stencil = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(pipeline.depth_test)
        .depth_write_enable(pipeline.depth_write)
        .depth_compare_op(vk::CompareOp::from_raw(pipeline.depth_compare as i32))
        .depth_bounds_test_enable(pipeline.depth_bounds_test)
        .min_depth_bounds(pipeline.depth_bounds[0])
        .max_depth_bounds(pipeline.depth_bounds[1])
        .stencil_test_enable(pipeline.stencil_test)
        .front(stencil_state(&pipeline.stencil_front))
        .back(stencil_state(&pipeline.stencil_back));
    if let Some(variant) = variant {
        use godray_frame::history::VariantKind;
        match variant {
            VariantKind::DepthTestDisabled | VariantKind::StencilTestDisabled => {
                if !pipeline.has_state(pipeline_state::DEPTH_STENCIL) {
                    return Err(Error::UnsupportedObject {
                        id: id.raw(),
                        operation: "a depth test variant of a pipeline that carries no depth stencil state",
                    });
                }
                depth_stencil = match variant {
                    VariantKind::DepthTestDisabled => depth_stencil
                        .depth_test_enable(false)
                        .depth_bounds_test_enable(false),
                    VariantKind::StencilTestDisabled => depth_stencil.stencil_test_enable(false),
                    _ => unreachable!(
                        "godray only derives depth variants from depth and stencil variants"
                    ),
                };
            }
            VariantKind::CullingDisabled | VariantKind::RasterizerDiscardDisabled => {
                if !pipeline.has_state(pipeline_state::RASTERIZATION) {
                    return Err(Error::UnsupportedObject {
                        id: id.raw(),
                        operation: "a rasterization variant of a pipeline that carries no rasterization state",
                    });
                }
                rasterization = match variant {
                    VariantKind::CullingDisabled => {
                        rasterization.cull_mode(vk::CullModeFlags::NONE)
                    }
                    VariantKind::RasterizerDiscardDisabled => {
                        rasterization.rasterizer_discard_enable(false)
                    }
                    _ => unreachable!(
                        "godray only derives rasterization variants from rasterization overrides"
                    ),
                };
            }
            VariantKind::WriteMaskDisabled { .. } | VariantKind::BlendDisabled { .. } => {}
        }
    }
    let blend_attachments: Vec<vk::PipelineColorBlendAttachmentState> = pipeline
        .color_attachments
        .iter()
        .enumerate()
        .map(|(index, attachment)| {
            let (blend_enable, write_mask) = match variant {
                Some(godray_frame::history::VariantKind::WriteMaskDisabled { slot })
                    if slot as usize == index =>
                {
                    (attachment.blend_enable, 0xF)
                }
                Some(godray_frame::history::VariantKind::BlendDisabled { slot })
                    if slot as usize == index =>
                {
                    (false, attachment.write_mask)
                }
                _ => (attachment.blend_enable, attachment.write_mask),
            };
            vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(blend_enable)
                .src_color_blend_factor(vk::BlendFactor::from_raw(attachment.source_color as i32))
                .dst_color_blend_factor(vk::BlendFactor::from_raw(
                    attachment.destination_color as i32,
                ))
                .color_blend_op(vk::BlendOp::from_raw(attachment.color_op as i32))
                .src_alpha_blend_factor(vk::BlendFactor::from_raw(attachment.source_alpha as i32))
                .dst_alpha_blend_factor(vk::BlendFactor::from_raw(
                    attachment.destination_alpha as i32,
                ))
                .alpha_blend_op(vk::BlendOp::from_raw(attachment.alpha_op as i32))
                .color_write_mask(vk::ColorComponentFlags::from_raw(write_mask))
        })
        .collect();
    let color_write_values: Vec<vk::Bool32> = pipeline
        .color_write_enable
        .as_ref()
        .map(|values| {
            values
                .iter()
                .map(|value| vk::Bool32::from(*value))
                .collect()
        })
        .unwrap_or_default();
    let mut color_write = pipeline
        .color_write_enable
        .as_ref()
        .filter(|values| !values.is_empty() && target.has_extension("VK_EXT_color_write_enable"))
        .map(|_| {
            vk::PipelineColorWriteCreateInfoEXT::default().color_write_enables(&color_write_values)
        });
    let mut color_blend_advanced = pipeline
        .color_blend_advanced
        .filter(|_| target.has_extension("VK_EXT_blend_operation_advanced"))
        .map(|advanced| {
            vk::PipelineColorBlendAdvancedStateCreateInfoEXT::default()
                .src_premultiplied(advanced.source_premultiplied)
                .dst_premultiplied(advanced.destination_premultiplied)
                .blend_overlap(vk::BlendOverlapEXT::from_raw(advanced.blend_overlap as i32))
        });
    let mut color_blend = vk::PipelineColorBlendStateCreateInfo::default()
        .logic_op_enable(pipeline.logic_op_enable)
        .logic_op(vk::LogicOp::from_raw(pipeline.logic_op as i32))
        .attachments(&blend_attachments)
        .blend_constants(pipeline.blend_constants);
    if let Some(node) = color_write.as_mut() {
        color_blend = color_blend.push_next(node);
    }
    if let Some(node) = color_blend_advanced.as_mut() {
        color_blend = color_blend.push_next(node);
    }
    let dynamic_states: Vec<vk::DynamicState> = pipeline
        .dynamic_states
        .iter()
        .map(|state| vk::DynamicState::from_raw(*state as i32))
        .collect();
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let layout = pipeline_layout(tables, pipeline.layout)?;
    let render_pass = match pipeline.render_pass {
        Some(render_pass) => tables
            .render_passes
            .get(&render_pass)
            .copied()
            .ok_or(Error::MissingObject(render_pass.raw()))?,
        None => vk::RenderPass::null(),
    };
    let color_formats: Vec<vk::Format> = pipeline
        .rendering_color_formats
        .iter()
        .map(|format| vk::Format::from_raw(*format as i32))
        .collect();
    let mut rendering_info = vk::PipelineRenderingCreateInfo::default()
        .view_mask(pipeline.rendering_view_mask)
        .color_attachment_formats(&color_formats)
        .depth_attachment_format(vk::Format::from_raw(pipeline.rendering_depth_format as i32))
        .stencil_attachment_format(vk::Format::from_raw(
            pipeline.rendering_stencil_format as i32,
        ));
    let library_handles = pipeline
        .libraries
        .iter()
        .map(|library| {
            linked
                .get(library)
                .copied()
                .ok_or(Error::MissingObject(library.raw()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut library_chain = vk::PipelineLibraryCreateInfoKHR::default();
    let mut fragment_shading_rate = pipeline.fragment_shading_rate.map(|rate| {
        vk::PipelineFragmentShadingRateStateCreateInfoKHR::default()
            .fragment_size(vk::Extent2D {
                width: rate.extent[0],
                height: rate.extent[1],
            })
            .combiner_ops([
                vk::FragmentShadingRateCombinerOpKHR::from_raw(rate.combiner_ops[0] as i32),
                vk::FragmentShadingRateCombinerOpKHR::from_raw(rate.combiner_ops[1] as i32),
            ])
    });
    let mut fragment_shading_rate_enum = pipeline.fragment_shading_rate_enum.map(|state| {
        vk::PipelineFragmentShadingRateEnumStateCreateInfoNV {
            s_type: vk::StructureType::PIPELINE_FRAGMENT_SHADING_RATE_ENUM_STATE_CREATE_INFO_NV,
            p_next: std::ptr::null(),
            shading_rate_type: vk::FragmentShadingRateTypeNV::from_raw(state.rate_type as i32),
            shading_rate: vk::FragmentShadingRateNV::from_raw(state.rate as i32),
            combiner_ops: [
                vk::FragmentShadingRateCombinerOpKHR::from_raw(state.combiner_ops[0] as i32),
                vk::FragmentShadingRateCombinerOpKHR::from_raw(state.combiner_ops[1] as i32),
            ],
            _marker: std::marker::PhantomData,
        }
    });
    let mut representative_fragment_test = pipeline.representative_fragment_test.map(|enable| {
        vk::PipelineRepresentativeFragmentTestStateCreateInfoNV {
            s_type: vk::StructureType::PIPELINE_REPRESENTATIVE_FRAGMENT_TEST_STATE_CREATE_INFO_NV,
            p_next: std::ptr::null(),
            representative_fragment_test_enable: vk::Bool32::from(enable),
            _marker: std::marker::PhantomData,
        }
    });
    let location_table: Vec<vk::SampleLocationEXT> = pipeline
        .sample_locations
        .as_ref()
        .map(|locations| {
            locations
                .locations
                .iter()
                .map(|location| vk::SampleLocationEXT {
                    x: location.x,
                    y: location.y,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut sample_locations = pipeline.sample_locations.as_ref().map(|locations| {
        vk::PipelineSampleLocationsStateCreateInfoEXT::default()
            .sample_locations_enable(locations.enable)
            .sample_locations_info(
                vk::SampleLocationsInfoEXT::default()
                    .sample_locations_per_pixel(vk::SampleCountFlags::from_raw(locations.samples))
                    .sample_location_grid_size(vk::Extent2D {
                        width: locations.grid[0],
                        height: locations.grid[1],
                    })
                    .sample_locations(&location_table),
            )
    });
    if let Some(locations) = sample_locations.as_mut() {
        multisample = multisample.push_next(locations);
    }
    let mut library_flags = vk::GraphicsPipelineLibraryCreateInfoEXT::default().flags(
        vk::GraphicsPipelineLibraryFlagsEXT::from_raw(pipeline.library_flags),
    );
    let attachment_location_values: Vec<u32> = pipeline
        .attachment_location
        .as_ref()
        .map(|location| location.color_attachment_locations.clone())
        .unwrap_or_default();
    let mut attachment_location_info = pipeline.attachment_location.as_ref().map(|location| {
        vk::RenderingAttachmentLocationInfoKHR {
            color_attachment_count: location.color_attachment_count,
            p_color_attachment_locations: if attachment_location_values.is_empty() {
                std::ptr::null()
            } else {
                attachment_location_values.as_ptr()
            },
            ..Default::default()
        }
    });
    let input_attachment_colors: Vec<u32> = pipeline
        .input_attachment_index
        .as_ref()
        .map(|index| index.color_attachment_input_indices.clone())
        .unwrap_or_default();
    let input_attachment_depth = pipeline
        .input_attachment_index
        .as_ref()
        .and_then(|index| index.depth_input_attachment_index);
    let input_attachment_stencil = pipeline
        .input_attachment_index
        .as_ref()
        .and_then(|index| index.stencil_input_attachment_index);
    let mut input_attachment_index_info = pipeline.input_attachment_index.as_ref().map(|index| {
        vk::RenderingInputAttachmentIndexInfoKHR {
            color_attachment_count: index.color_attachment_count,
            p_color_attachment_input_indices: if input_attachment_colors.is_empty() {
                std::ptr::null()
            } else {
                input_attachment_colors.as_ptr()
            },
            p_depth_input_attachment_index: input_attachment_depth
                .as_ref()
                .map_or(std::ptr::null(), |value| value as *const u32),
            p_stencil_input_attachment_index: input_attachment_stencil
                .as_ref()
                .map_or(std::ptr::null(), |value| value as *const u32),
            ..Default::default()
        }
    });
    let mut robustness = if target.supports_robustness() {
        pipeline.robustness.as_ref().map(robustness_info)
    } else {
        None
    };
    let mut info = vk::GraphicsPipelineCreateInfo::default()
        .flags(replay_pipeline_flags(pipeline.flags))
        .layout(layout)
        .render_pass(render_pass)
        .subpass(pipeline.subpass);
    let custom_resolve_formats: Vec<vk::Format> = pipeline
        .custom_resolve
        .as_ref()
        .map(|resolve| {
            resolve
                .color_formats
                .iter()
                .map(|format| vk::Format::from_raw(*format as i32))
                .collect()
        })
        .unwrap_or_default();
    let mut custom_resolve = pipeline.custom_resolve.as_ref().map(|resolve| {
        crate::address::CustomResolveCreateInfoExt {
            s_type: crate::address::STRUCTURE_TYPE_CUSTOM_RESOLVE_CREATE_INFO_EXT,
            p_next: info.p_next,
            custom_resolve: u32::from(resolve.enabled),
            color_attachment_count: resolve.color_formats.len() as u32,
            p_color_attachment_formats: custom_resolve_formats.as_ptr(),
            depth_attachment_format: vk::Format::from_raw(resolve.depth_format as i32),
            stencil_attachment_format: vk::Format::from_raw(resolve.stencil_format as i32),
        }
    });
    if let Some(resolve) = custom_resolve.as_mut() {
        resolve.p_next = info.p_next;
        info.p_next = (resolve as *const crate::address::CustomResolveCreateInfoExt).cast();
    }
    if let Some(location) = attachment_location_info.as_mut() {
        info = info.push_next(location);
    }
    if let Some(index) = input_attachment_index_info.as_mut() {
        info = info.push_next(index);
    }
    if let Some(node) = robustness.as_mut() {
        info = info.push_next(node);
    }
    if !stages.is_empty() {
        info = info.stages(&stages);
    }
    if pipeline.has_state(pipeline_state::VERTEX_INPUT) && !mesh_shaded(pipeline) {
        info = info.vertex_input_state(&vertex_input);
    }
    if pipeline.has_state(pipeline_state::INPUT_ASSEMBLY) && !mesh_shaded(pipeline) {
        info = info.input_assembly_state(&input_assembly);
    }
    if pipeline.has_state(pipeline_state::VIEWPORT) {
        info = info.viewport_state(&viewport);
    }
    if pipeline.has_state(pipeline_state::RASTERIZATION) {
        info = info.rasterization_state(&rasterization);
    }
    if pipeline.has_state(pipeline_state::MULTISAMPLE) {
        info = info.multisample_state(&multisample);
    }
    if pipeline.has_state(pipeline_state::DEPTH_STENCIL) {
        info = info.depth_stencil_state(&depth_stencil);
    }
    if pipeline.has_state(pipeline_state::COLOR_BLEND) {
        info = info.color_blend_state(&color_blend);
    }
    if pipeline.has_state(pipeline_state::DYNAMIC) {
        info = info.dynamic_state(&dynamic);
    }
    if let Some(tessellation) = tessellation.as_ref() {
        info = info.tessellation_state(tessellation);
    }
    if pipeline.has_state(pipeline_state::RENDERING) {
        info = info.push_next(&mut rendering_info);
    }
    if !library_handles.is_empty() {
        library_chain = library_chain.libraries(&library_handles);
        info = info.push_next(&mut library_chain);
    }
    if pipeline.library_flags != 0 {
        info = info.push_next(&mut library_flags);
    }
    if let Some(rate) = fragment_shading_rate.as_mut() {
        info = info.push_next(rate);
    }
    if let Some(rate) = fragment_shading_rate_enum.as_mut() {
        info = info.push_next(rate);
    }
    if let Some(test) = representative_fragment_test.as_mut() {
        info = info.push_next(test);
    }
    let discard_tables: Vec<vk::Rect2D> = pipeline
        .discard_rectangles
        .as_ref()
        .map(|discard| {
            discard
                .rectangles
                .iter()
                .map(|rectangle| vk::Rect2D {
                    offset: vk::Offset2D {
                        x: rectangle.offset[0],
                        y: rectangle.offset[1],
                    },
                    extent: vk::Extent2D {
                        width: rectangle.extent[0],
                        height: rectangle.extent[1],
                    },
                })
                .collect()
        })
        .unwrap_or_default();
    let mut discard_rectangles = pipeline.discard_rectangles.as_ref().map(|discard| {
        vk::PipelineDiscardRectangleStateCreateInfoEXT::default()
            .discard_rectangle_mode(vk::DiscardRectangleModeEXT::from_raw(discard.mode as i32))
            .discard_rectangles(&discard_tables)
    });
    if let Some(discard) = discard_rectangles.as_mut() {
        info = info.push_next(discard);
    }
    let flags2_value = replay_pipeline_flags2(pipeline.flags2, target);
    let mut flags2 = vk::PipelineCreateFlags2CreateInfoKHR::default()
        .flags(vk::PipelineCreateFlags2KHR::from_raw(flags2_value));
    if flags2_value != 0 {
        flags2.p_next = info.p_next;
        info.p_next = (&flags2 as *const vk::PipelineCreateFlags2CreateInfoKHR<'_>).cast();
    }
    let mut shader_groups = (!shader_group_infos.is_empty() || !referenced_pipelines.is_empty())
        .then(|| {
            vk::GraphicsPipelineShaderGroupsCreateInfoNV::default()
                .groups(&shader_group_infos)
                .pipelines(&referenced_pipelines)
        });
    if let Some(groups) = shader_groups.as_mut() {
        groups.p_next = info.p_next;
        info.p_next = (groups as *const vk::GraphicsPipelineShaderGroupsCreateInfoNV<'_>).cast();
    }
    let mut binary_chain = PipelineBinaryChain::build(tables, &pipeline.binaries)?;
    if let Some(chain) = binary_chain.as_mut() {
        info.p_next = chain.attach(info.p_next);
    }
    let pipelines = unsafe {
        target.device.create_graphics_pipelines(
            target.pipeline_cache,
            std::slice::from_ref(&info),
            None,
        )
    }
    .map_err(|(_, source)| Error::Vulkan {
        call: "vkCreateGraphicsPipelines",
        source,
    })?;
    Ok(pipelines[0])
}

fn pipeline_library_group_handles_supported(context: &Context) -> bool {
    context.has_extension("VK_KHR_pipeline_library_group_handles")
        || context.has_extension("VK_EXT_pipeline_library_group_handles")
}

fn ray_tracing_group_handles(
    scene: &Scene,
    id: ObjectId,
    pipeline: &godray_model::vulkan::RayTracingPipeline,
    handle: vk::Pipeline,
    group_count: u32,
    size: usize,
) -> Result<Vec<u8>, Error> {
    let realm = scene.owner(id)?;
    if pipeline.nv {
        let mut replay = vec![0u8; size];
        unsafe {
            scene
                .nv_ray_tracing_loader(realm)
                .get_ray_tracing_shader_group_handles(handle, 0, group_count, &mut replay)
        }
        .map_err(|source| Error::Vulkan {
            call: "vkGetRayTracingShaderGroupHandlesNV",
            source,
        })?;
        Ok(replay)
    } else {
        unsafe {
            scene
                .ray_tracing_loader(realm)
                .get_ray_tracing_shader_group_handles(handle, 0, group_count, size)
        }
        .map_err(|source| Error::Vulkan {
            call: "vkGetRayTracingShaderGroupHandlesKHR",
            source,
        })
    }
}

fn compile_ray_tracing(
    tables: &PipelineTables,
    linked: &std::collections::BTreeMap<ObjectId, vk::Pipeline>,
    target: &CompileTarget,
    id: ObjectId,
    pipeline: &godray_model::vulkan::RayTracingPipeline,
) -> Result<vk::Pipeline, Error> {
    if pipeline.stages.is_empty() && pipeline.libraries.is_empty() {
        return Err(Error::MissingShaderStages(id));
    }
    let binary_pipeline = !pipeline.binaries.is_empty();
    let entry_points: Vec<CString> = pipeline
        .stages
        .iter()
        .map(|stage| c_string(&stage.entry_point))
        .collect::<Result<_, Error>>()?;
    let specializations: Vec<SpecializationBuild> = pipeline
        .stages
        .iter()
        .map(SpecializationBuild::from)
        .collect();
    let specialization_infos: Vec<Option<vk::SpecializationInfo<'_>>> = specializations
        .iter()
        .map(SpecializationBuild::info)
        .collect();
    let mapping_builds: Vec<Option<crate::mapping::MappingBuild>> = if binary_pipeline {
        (0..pipeline.stages.len()).map(|_| None).collect()
    } else {
        pipeline
            .stages
            .iter()
            .map(|stage| {
                crate::mapping::MappingBuild::build(
                    &stage.mappings,
                    &tables.ycbcr_conversions,
                    target.has_extension("VK_EXT_border_color_swizzle"),
                )
            })
            .collect::<Result<_, Error>>()?
    };
    let mut stage_robustness: Vec<Option<vk::PipelineRobustnessCreateInfoEXT<'static>>> = pipeline
        .stages
        .iter()
        .map(|stage| {
            if target.supports_robustness() {
                stage.robustness.as_ref().map(robustness_info)
            } else {
                None
            }
        })
        .collect();
    let stages: Vec<vk::PipelineShaderStageCreateInfo> = pipeline
        .stages
        .iter()
        .zip(entry_points.iter())
        .zip(specialization_infos.iter())
        .zip(mapping_builds.iter())
        .zip(stage_robustness.iter_mut())
        .map(
            |((((stage, entry), specialization), mapping), robustness)| {
                let module = if binary_pipeline && stage.module.is_none() {
                    vk::ShaderModule::null()
                } else {
                    tables
                        .shaders
                        .get(&stage.module)
                        .copied()
                        .ok_or(Error::MissingObject(stage.module.raw()))?
                };
                let mut info = vk::PipelineShaderStageCreateInfo::default()
                    .stage(raw_stage_flags(stage.stage))
                    .module(module)
                    .name(entry.as_c_str());
                if let Some(specialization) = specialization.as_ref() {
                    info = info.specialization_info(specialization);
                }
                let mut next = mapping
                    .as_ref()
                    .map_or(std::ptr::null(), crate::mapping::MappingBuild::as_ptr);
                if let Some(node) = robustness.as_mut() {
                    node.p_next = next;
                    next = std::ptr::from_ref(&*node).cast();
                }
                info.p_next = next;
                Ok(info)
            },
        )
        .collect::<Result<_, Error>>()?;
    let layout = pipeline_layout(tables, pipeline.layout)?;
    if pipeline.nv {
        if !pipeline.libraries.is_empty()
            || !pipeline.binaries.is_empty()
            || pipeline.library_interface.is_some()
            || !pipeline.dynamic_states.is_empty()
            || pipeline.allow_cluster_acceleration_structure
        {
            return Err(Error::UnsupportedCapture(format!(
                "ray tracing pipeline #{id} mixes VK_NV_ray_tracing with state its creation API does not accept"
            )));
        }
        let groups: Vec<vk::RayTracingShaderGroupCreateInfoNV> = pipeline
            .groups
            .iter()
            .map(|group| {
                vk::RayTracingShaderGroupCreateInfoNV::default()
                    .ty(vk::RayTracingShaderGroupTypeKHR::from_raw(
                        group.kind as i32,
                    ))
                    .general_shader(group.general)
                    .closest_hit_shader(group.closest_hit)
                    .any_hit_shader(group.any_hit)
                    .intersection_shader(group.intersection)
            })
            .collect();
        let mut info = vk::RayTracingPipelineCreateInfoNV::default()
            .flags(replay_pipeline_flags(pipeline.flags))
            .max_recursion_depth(pipeline.max_recursion_depth)
            .layout(layout)
            .base_pipeline_index(-1);
        if !stages.is_empty() {
            info = info.stages(&stages);
        }
        if !groups.is_empty() {
            info = info.groups(&groups);
        }
        let pipelines = unsafe {
            target.nv_ray_tracing.create_ray_tracing_pipelines(
                target.pipeline_cache,
                std::slice::from_ref(&info),
                None,
            )
        }
        .map_err(|(_, source)| Error::Vulkan {
            call: "vkCreateRayTracingPipelinesNV",
            source,
        })?;
        return Ok(pipelines[0]);
    }
    let groups: Vec<vk::RayTracingShaderGroupCreateInfoKHR> = pipeline
        .groups
        .iter()
        .map(|group| {
            vk::RayTracingShaderGroupCreateInfoKHR::default()
                .ty(vk::RayTracingShaderGroupTypeKHR::from_raw(
                    group.kind as i32,
                ))
                .general_shader(group.general)
                .closest_hit_shader(group.closest_hit)
                .any_hit_shader(group.any_hit)
                .intersection_shader(group.intersection)
        })
        .collect();
    let dynamic_states: Vec<vk::DynamicState> = pipeline
        .dynamic_states
        .iter()
        .map(|state| vk::DynamicState::from_raw(*state as i32))
        .collect();
    let mut dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let library_handles = pipeline
        .libraries
        .iter()
        .map(|library| {
            linked
                .get(library)
                .copied()
                .ok_or(Error::MissingObject(library.raw()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let library_interface = pipeline.library_interface.map(|interface| {
        vk::RayTracingPipelineInterfaceCreateInfoKHR::default()
            .max_pipeline_ray_payload_size(interface.max_payload_size)
            .max_pipeline_ray_hit_attribute_size(interface.max_hit_attribute_size)
    });
    let mut library_chain = vk::PipelineLibraryCreateInfoKHR::default();
    let mut info = vk::RayTracingPipelineCreateInfoKHR::default()
        .flags(replay_pipeline_flags(pipeline.flags))
        .max_pipeline_ray_recursion_depth(pipeline.max_recursion_depth)
        .layout(layout);
    if !stages.is_empty() {
        info = info.stages(&stages);
    }
    if !groups.is_empty() {
        info = info.groups(&groups);
    }
    if let Some(interface) = library_interface.as_ref() {
        info = info.library_interface(interface);
    }
    if !library_handles.is_empty() {
        library_chain = library_chain.libraries(&library_handles);
        info = info.library_info(&library_chain);
    }
    let mut chain: *const std::ffi::c_void = std::ptr::null();
    if !dynamic_states.is_empty() {
        dynamic.p_next = chain;
        chain = (&dynamic as *const vk::PipelineDynamicStateCreateInfo<'_>).cast();
    }
    info.p_next = chain;
    let cluster = crate::address::RayTracingPipelineClusterAccelerationStructureCreateInfoNv {
        s_type: crate::address::STRUCTURE_TYPE_RAY_TRACING_PIPELINE_CLUSTER_ACCELERATION_STRUCTURE_CREATE_INFO_NV,
        p_next: info.p_next,
        allow_cluster_acceleration_structure: 1,
    };
    if pipeline.allow_cluster_acceleration_structure {
        info.p_next = (&cluster
            as *const crate::address::RayTracingPipelineClusterAccelerationStructureCreateInfoNv)
            .cast();
    }
    let flags2_value = replay_pipeline_flags2(pipeline.flags2, target);
    let mut flags2 = vk::PipelineCreateFlags2CreateInfoKHR::default()
        .flags(vk::PipelineCreateFlags2KHR::from_raw(flags2_value));
    if flags2_value != 0 {
        flags2.p_next = info.p_next;
        info.p_next = (&flags2 as *const vk::PipelineCreateFlags2CreateInfoKHR<'_>).cast();
    }
    let mut robustness = if target.supports_robustness() {
        pipeline.robustness.as_ref().map(robustness_info)
    } else {
        None
    };
    if let Some(node) = robustness.as_mut() {
        node.p_next = info.p_next;
        info.p_next = std::ptr::from_ref(&*node).cast();
    }
    let mut binary_chain = PipelineBinaryChain::build(tables, &pipeline.binaries)?;
    if let Some(chain) = binary_chain.as_mut() {
        info.p_next = chain.attach(info.p_next);
    }
    let pipelines = unsafe {
        target.ray_tracing.create_ray_tracing_pipelines(
            vk::DeferredOperationKHR::null(),
            target.pipeline_cache,
            std::slice::from_ref(&info),
            None,
        )
    }
    .map_err(|(_, source)| Error::Vulkan {
        call: "vkCreateRayTracingPipelinesKHR",
        source,
    })?;
    Ok(pipelines[0])
}

fn compile_compute(
    tables: &PipelineTables,
    target: &CompileTarget,
    pipeline: &godray_model::vulkan::ComputePipeline,
) -> Result<vk::Pipeline, Error> {
    let binary_pipeline = !pipeline.binaries.is_empty();
    let module = if binary_pipeline && pipeline.stage.module.is_none() {
        vk::ShaderModule::null()
    } else {
        tables
            .shaders
            .get(&pipeline.stage.module)
            .copied()
            .ok_or(Error::MissingObject(pipeline.stage.module.raw()))?
    };
    let layout = pipeline_layout(tables, pipeline.layout)?;
    let entry = c_string(&pipeline.stage.entry_point)?;
    let specialization = SpecializationBuild::from(&pipeline.stage);
    let specialization_info = specialization.info();
    let mapping = if binary_pipeline {
        None
    } else {
        crate::mapping::MappingBuild::build(
            &pipeline.stage.mappings,
            &tables.ycbcr_conversions,
            target.has_extension("VK_EXT_border_color_swizzle"),
        )?
    };
    let mut stage_robustness = if target.supports_robustness() {
        pipeline.stage.robustness.as_ref().map(robustness_info)
    } else {
        None
    };
    let mut info = vk::ComputePipelineCreateInfo::default()
        .flags(replay_pipeline_flags(pipeline.flags))
        .stage(
            vk::PipelineShaderStageCreateInfo::default()
                .stage(raw_stage_flags(pipeline.stage.stage))
                .module(module)
                .name(entry.as_c_str()),
        )
        .layout(layout);
    if let Some(specialization) = specialization_info.as_ref() {
        info = info.stage(info.stage.specialization_info(specialization));
    }
    let mut next = mapping
        .as_ref()
        .map_or(std::ptr::null(), crate::mapping::MappingBuild::as_ptr);
    if let Some(node) = stage_robustness.as_mut() {
        node.p_next = next;
        next = std::ptr::from_ref(&*node).cast();
    }
    info.stage.p_next = next;
    let flags2_value = replay_pipeline_flags2(pipeline.flags2, target);
    let mut flags2 = vk::PipelineCreateFlags2CreateInfoKHR::default()
        .flags(vk::PipelineCreateFlags2KHR::from_raw(flags2_value));
    if flags2_value != 0 {
        flags2.p_next = info.p_next;
        info.p_next = (&flags2 as *const vk::PipelineCreateFlags2CreateInfoKHR<'_>).cast();
    }
    let mut indirect_info = pipeline
        .indirect
        .map(
            |indirect| -> Result<vk::ComputePipelineIndirectBufferInfoNV<'_>, Error> {
                let address = tables
                    .buffer_addresses
                    .get(&indirect.buffer)
                    .copied()
                    .ok_or(Error::MissingBufferAddress(indirect.buffer))?
                    .checked_add(indirect.offset)
                    .ok_or(Error::MissingBufferAddress(indirect.buffer))?;
                Ok(vk::ComputePipelineIndirectBufferInfoNV::default()
                    .device_address(address)
                    .size(indirect.size))
            },
        )
        .transpose()?;
    if let Some(indirect_info) = indirect_info.as_mut() {
        indirect_info.p_next = info.p_next;
        info.p_next = (indirect_info as *const vk::ComputePipelineIndirectBufferInfoNV<'_>).cast();
    }
    let mut subpass_shading = match pipeline.subpass_shading {
        Some(subpass) => {
            let render_pass = if subpass.render_pass.is_none() {
                vk::RenderPass::null()
            } else {
                *tables
                    .render_passes
                    .get(&subpass.render_pass)
                    .ok_or(Error::MissingObject(subpass.render_pass.raw()))?
            };
            Some(crate::address::SubpassShadingPipelineCreateInfoHuawei {
                s_type: crate::address::STRUCTURE_TYPE_SUBPASS_SHADING_PIPELINE_CREATE_INFO_HUAWEI,
                p_next: std::ptr::null(),
                render_pass,
                subpass: subpass.subpass,
            })
        }
        None => None,
    };
    if let Some(subpass) = subpass_shading.as_mut() {
        subpass.p_next = info.p_next;
        info.p_next =
            (subpass as *const crate::address::SubpassShadingPipelineCreateInfoHuawei).cast();
    }
    let mut robustness = if target.supports_robustness() {
        pipeline.robustness.as_ref().map(robustness_info)
    } else {
        None
    };
    if let Some(node) = robustness.as_mut() {
        node.p_next = info.p_next;
        info.p_next = std::ptr::from_ref(&*node).cast();
    }
    let mut binary_chain = PipelineBinaryChain::build(tables, &pipeline.binaries)?;
    if let Some(chain) = binary_chain.as_mut() {
        info.p_next = chain.attach(info.p_next);
    }
    let pipelines = unsafe {
        target.device.create_compute_pipelines(
            target.pipeline_cache,
            std::slice::from_ref(&info),
            None,
        )
    }
    .map_err(|(_, source)| Error::Vulkan {
        call: "vkCreateComputePipelines",
        source,
    })?;
    Ok(pipelines[0])
}

struct DataGraphResourceNodes {
    _layouts: Vec<godray_model::vulkan::data_graph::DataGraphPipelineResourceInfoImageLayoutArm>,
    _tensors: Vec<godray_model::vulkan::tensor::TensorDescriptionArm>,
    infos: Vec<godray_model::vulkan::data_graph::DataGraphPipelineResourceInfoArm>,
}

fn data_graph_resource_nodes(
    pipeline: &godray_model::vulkan::DataGraphPipeline,
) -> Result<DataGraphResourceNodes, Error> {
    use godray_model::vulkan::data_graph as dg;
    use godray_model::vulkan::tensor as tm;
    let mut layouts = Vec::with_capacity(pipeline.resources.len());
    let mut tensors = Vec::with_capacity(pipeline.resources.len());
    let mut infos = Vec::with_capacity(pipeline.resources.len());
    for resource in &pipeline.resources {
        let tensor = match &resource.tensor {
            Some(tensor) => {
                tensors.push(tm::TensorDescriptionArm {
                    s_type: tm::STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM,
                    p_next: std::ptr::null(),
                    tiling: tensor.tiling as i32,
                    format: tensor.format as i32,
                    dimension_count: u32::try_from(tensor.dimensions.len()).map_err(|_| {
                        Error::UnsupportedCapture(
                            "a data graph resource tensor carries more dimensions than replay can express"
                                .to_owned(),
                        )
                    })?,
                    p_dimensions: tensor.dimensions.as_ptr(),
                    p_strides: if tensor.strides.is_empty() {
                        std::ptr::null()
                    } else {
                        tensor.strides.as_ptr()
                    },
                    usage: tensor.usage,
                });
                let pointer = std::ptr::from_ref(tensors.last().expect("tensor was inserted"))
                    .cast::<std::ffi::c_void>();
                Some(pointer)
            }
            None => None,
        };
        let layout = match resource.image_layout {
            Some(layout) => {
                layouts.push(dg::DataGraphPipelineResourceInfoImageLayoutArm {
                    s_type: dg::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_RESOURCE_INFO_IMAGE_LAYOUT_ARM,
                    p_next: tensor.unwrap_or(std::ptr::null()),
                    layout: layout as i32,
                });
                let pointer = std::ptr::from_ref(layouts.last().expect("layout was inserted"))
                    .cast::<std::ffi::c_void>();
                Some(pointer)
            }
            None => tensor,
        };
        infos.push(dg::DataGraphPipelineResourceInfoArm {
            s_type: dg::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_RESOURCE_INFO_ARM,
            p_next: layout.unwrap_or(std::ptr::null()),
            descriptor_set: resource.descriptor_set,
            binding: resource.binding,
            array_element: resource.array_element,
        });
    }
    Ok(DataGraphResourceNodes {
        _layouts: layouts,
        _tensors: tensors,
        infos,
    })
}

fn compile_data_graph(
    tables: &PipelineTables,
    target: &CompileTarget,
    pipeline: &godray_model::vulkan::DataGraphPipeline,
) -> Result<vk::Pipeline, Error> {
    use godray_model::vulkan::DataGraphPipelineSource;
    let graph_shader = match &pipeline.source {
        DataGraphPipelineSource::Shader(shader) => shader,
        DataGraphPipelineSource::Identifier(_) => {
            return Err(Error::UnsupportedCapture(
                "a data graph pipeline was created from an identifier that capture did not resolve to a defining pipeline"
                    .to_owned(),
            ));
        }
        DataGraphPipelineSource::SingleNode(node) => {
            return compile_data_graph_single_node(tables, target, pipeline, node);
        }
    };
    let create = target
        .data_graph
        .ok_or(Error::MissingExtension("VK_ARM_data_graph"))?;
    let module = tables
        .shaders
        .get(&graph_shader.module)
        .copied()
        .ok_or(Error::MissingObject(graph_shader.module.raw()))?;
    let layout = pipeline_layout(tables, pipeline.layout)?;
    let entry = c_string(&graph_shader.entry_point)?;
    let resource_nodes = data_graph_resource_nodes(pipeline)?;
    let resources = &resource_nodes.infos;
    let mut sparsities: Vec<
        Vec<
            godray_model::vulkan::data_graph::DataGraphPipelineConstantTensorSemiStructuredSparsityInfoArm,
        >,
    > = graph_shader
        .constants
        .iter()
        .map(|constant| {
            constant
                .sparsity
                .iter()
                .map(|sparsity| {
                    godray_model::vulkan::data_graph::DataGraphPipelineConstantTensorSemiStructuredSparsityInfoArm {
                        s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CONSTANT_TENSOR_SEMI_STRUCTURED_SPARSITY_INFO_ARM,
                        p_next: std::ptr::null(),
                        dimension: sparsity.dimension,
                        zero_count: sparsity.zero_count,
                        group_size: sparsity.group_size,
                    }
                })
                .collect()
        })
        .collect();
    for list in &mut sparsities {
        for index in 0..list.len().saturating_sub(1) {
            let next = list.as_ptr().wrapping_add(index + 1);
            list[index].p_next = next.cast();
        }
    }
    let tensors: Vec<godray_model::vulkan::tensor::TensorDescriptionArm> = graph_shader
        .constants
        .iter()
        .enumerate()
        .map(|(index, constant)| -> Result<_, Error> {
            let tensor = constant.tensor.as_ref().ok_or_else(|| {
                Error::UnsupportedCapture(
                    "a data graph constant carries no tensor description, so replay cannot rebuild its size"
                        .to_owned(),
                )
            })?;
            let sparsity = &sparsities[index];
            Ok(godray_model::vulkan::tensor::TensorDescriptionArm {
                s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM,
                p_next: if sparsity.is_empty() {
                    std::ptr::null()
                } else {
                    sparsity.as_ptr().cast()
                },
                tiling: tensor.tiling as i32,
                format: tensor.format as i32,
                dimension_count: u32::try_from(tensor.dimensions.len()).map_err(|_| {
                    Error::UnsupportedCapture(
                        "a data graph constant tensor carries more dimensions than replay can express"
                            .to_owned(),
                    )
                })?,
                p_dimensions: tensor.dimensions.as_ptr(),
                p_strides: if tensor.strides.is_empty() {
                    std::ptr::null()
                } else {
                    tensor.strides.as_ptr()
                },
                usage: tensor.usage,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let constants: Vec<godray_model::vulkan::data_graph::DataGraphPipelineConstantArm> =
        graph_shader
            .constants
        .iter()
        .enumerate()
        .map(
            |(index, constant)| godray_model::vulkan::data_graph::DataGraphPipelineConstantArm {
                s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CONSTANT_ARM,
                p_next: tensors.as_ptr().wrapping_add(index).cast(),
                id: constant.id,
                p_constant_data: if constant.data.is_empty() {
                    std::ptr::NonNull::<u8>::dangling().as_ptr().cast()
                } else {
                    constant.data.as_ptr().cast()
                },
            },
        )
        .collect();
    let specialization = SpecializationBuild::from_specialization(&graph_shader.specialization);
    let specialization_entries: Vec<godray_model::vulkan::data_graph::SpecializationMapEntryArm> =
        specialization
            .entries
            .iter()
            .map(
                |entry| godray_model::vulkan::data_graph::SpecializationMapEntryArm {
                    constant_id: entry.constant_id,
                    offset: entry.offset,
                    size: entry.size,
                },
            )
            .collect();
    let specialization_info = if specialization_entries.is_empty() {
        None
    } else {
        Some(godray_model::vulkan::data_graph::SpecializationInfoArm {
            map_entry_count: specialization_entries.len() as u32,
            p_map_entries: specialization_entries.as_ptr(),
            data_size: specialization.data.len(),
            p_data: if specialization.data.is_empty() {
                std::ptr::NonNull::<u8>::dangling().as_ptr().cast()
            } else {
                specialization.data.as_ptr().cast()
            },
        })
    };
    let compiler_options = pipeline
        .compiler_options
        .as_ref()
        .map(|options| c_string(options))
        .transpose()?;
    let mut compiler = compiler_options.as_ref().map(|options| {
        godray_model::vulkan::data_graph::DataGraphPipelineCompilerControlCreateInfoArm {
            s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_COMPILER_CONTROL_CREATE_INFO_ARM,
            p_next: std::ptr::null(),
            p_vendor_options: options.as_ptr(),
        }
    });
    let engines: Option<Vec<godray_model::vulkan::data_graph::DataGraphProcessingEngineArm>> =
        pipeline.engines.as_ref().map(|engines| {
            engines
                .iter()
                .map(
                    |engine| godray_model::vulkan::data_graph::DataGraphProcessingEngineArm {
                        ty: engine.ty,
                        is_foreign: u32::from(engine.is_foreign),
                    },
                )
                .collect()
        });
    let constant_count = u32::try_from(constants.len()).map_err(|_| {
        Error::UnsupportedCapture(
            "a data graph pipeline carries more constants than replay can express".to_owned(),
        )
    })?;
    let engine_count = u32::try_from(engines.as_ref().map_or(0, Vec::len)).map_err(|_| {
        Error::UnsupportedCapture(
            "a data graph pipeline carries more processing engines than replay can express"
                .to_owned(),
        )
    })?;
    let mut engine_info = pipeline
        .engines
        .as_ref()
        .map(|_| {
            let raw = engines.as_deref().unwrap_or(&[]);
            godray_model::vulkan::data_graph::DataGraphProcessingEngineCreateInfoArm {
                s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PROCESSING_ENGINE_CREATE_INFO_ARM,
                p_next: std::ptr::null(),
                processing_engine_count: engine_count,
                p_processing_engines: if raw.is_empty() {
                    std::ptr::null()
                } else {
                    raw.as_ptr()
                },
            }
        });
    let mut shader = godray_model::vulkan::data_graph::DataGraphPipelineShaderModuleCreateInfoArm {
        s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SHADER_MODULE_CREATE_INFO_ARM,
        p_next: std::ptr::null(),
        module: module.as_raw(),
        p_name: entry.as_ptr(),
        p_specialization_info: specialization_info
            .as_ref()
            .map_or(std::ptr::null(), |info| info as *const _),
        constant_count,
        p_constants: if constants.is_empty() {
            std::ptr::null()
        } else {
            constants.as_ptr()
        },
    };
    let mut neural = pipeline.neural_statistics.map(|allow| {
        godray_model::vulkan::data_graph::DataGraphPipelineNeuralStatisticsCreateInfoArm {
            s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_NEURAL_STATISTICS_CREATE_INFO_ARM,
            p_next: std::ptr::null(),
            allow_neural_statistics: u32::from(allow),
        }
    });
    let mut head: *const std::ffi::c_void = std::ptr::null();
    if let Some(info) = neural.as_mut() {
        info.p_next = head;
        head = std::ptr::from_ref(&*info).cast::<std::ffi::c_void>();
    }
    if let Some(info) = compiler.as_mut() {
        info.p_next = head;
        head = std::ptr::from_ref(&*info).cast::<std::ffi::c_void>();
    }
    if let Some(info) = engine_info.as_mut() {
        info.p_next = head;
        head = std::ptr::from_ref(&*info).cast::<std::ffi::c_void>();
    }
    shader.p_next = head;
    head = std::ptr::from_ref(&shader).cast::<std::ffi::c_void>();
    let info = godray_model::vulkan::data_graph::DataGraphPipelineCreateInfoArm {
        s_type:
            godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CREATE_INFO_ARM,
        p_next: head,
        flags: pipeline.flags,
        layout: layout.as_raw(),
        resource_info_count: u32::try_from(resources.len()).map_err(|_| {
            Error::UnsupportedCapture(
                "a data graph pipeline carries more resource infos than replay can express"
                    .to_owned(),
            )
        })?,
        p_resource_infos: if resources.is_empty() {
            std::ptr::null()
        } else {
            resources.as_ptr()
        },
    };
    let mut handle = vk::Pipeline::null();
    let result = unsafe {
        create(
            target.device.handle().as_raw(),
            vk::DeferredOperationKHR::null(),
            target.pipeline_cache,
            1,
            &info,
            std::ptr::null(),
            &mut handle,
        )
    };
    if result != vk::Result::SUCCESS {
        return Err(Error::Vulkan {
            call: "vkCreateDataGraphPipelinesARM",
            source: result,
        });
    }
    Ok(handle)
}

fn compile_data_graph_single_node(
    tables: &PipelineTables,
    target: &CompileTarget,
    pipeline: &godray_model::vulkan::DataGraphPipeline,
    node: &godray_model::vulkan::DataGraphSingleNode,
) -> Result<vk::Pipeline, Error> {
    use godray_model::vulkan::data_graph as dg;
    let create = target
        .data_graph
        .ok_or(Error::MissingExtension("VK_ARM_data_graph"))?;
    let layout = pipeline_layout(tables, pipeline.layout)?;
    let resource_nodes = data_graph_resource_nodes(pipeline)?;
    let resources = &resource_nodes.infos;
    let connections: Vec<dg::DataGraphPipelineSingleNodeConnectionArm> = node
        .connections
        .iter()
        .map(|connection| dg::DataGraphPipelineSingleNodeConnectionArm {
            s_type: dg::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SINGLE_NODE_CONNECTION_ARM,
            p_next: std::ptr::null_mut(),
            set: connection.set,
            binding: connection.binding,
            connection: connection.connection as i32,
        })
        .collect();
    let mut single_node = dg::DataGraphPipelineSingleNodeCreateInfoArm {
        s_type: dg::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SINGLE_NODE_CREATE_INFO_ARM,
        p_next: std::ptr::null_mut(),
        node_type: node.node_type as i32,
        connection_count: u32::try_from(connections.len()).map_err(|_| {
            Error::UnsupportedCapture(
                "a data graph single node carries more connections than replay can express"
                    .to_owned(),
            )
        })?,
        p_connections: if connections.is_empty() {
            std::ptr::null()
        } else {
            connections.as_ptr()
        },
    };
    let mut optical_flow =
        node.optical_flow
            .map(|flow| dg::DataGraphPipelineOpticalFlowCreateInfoArm {
                s_type: dg::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_OPTICAL_FLOW_CREATE_INFO_ARM,
                p_next: std::ptr::null_mut(),
                width: flow.width,
                height: flow.height,
                image_format: flow.image_format as i32,
                flow_vector_format: flow.flow_vector_format as i32,
                cost_format: flow.cost_format as i32,
                output_grid_size: flow.output_grid_size,
                hint_grid_size: flow.hint_grid_size,
                performance_level: flow.performance_level as i32,
                flags: flow.flags,
            });
    let compiler_options = pipeline
        .compiler_options
        .as_ref()
        .map(|options| c_string(options))
        .transpose()?;
    let mut compiler = compiler_options.as_ref().map(|options| {
        dg::DataGraphPipelineCompilerControlCreateInfoArm {
            s_type: dg::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_COMPILER_CONTROL_CREATE_INFO_ARM,
            p_next: std::ptr::null(),
            p_vendor_options: options.as_ptr(),
        }
    });
    let engines: Vec<dg::DataGraphProcessingEngineArm> = pipeline
        .engines
        .as_ref()
        .map(|engines| {
            engines
                .iter()
                .map(|engine| dg::DataGraphProcessingEngineArm {
                    ty: engine.ty,
                    is_foreign: u32::from(engine.is_foreign),
                })
                .collect()
        })
        .unwrap_or_default();
    let mut engine_info =
        pipeline
            .engines
            .as_ref()
            .map(|_| dg::DataGraphProcessingEngineCreateInfoArm {
                s_type: dg::STRUCTURE_TYPE_DATA_GRAPH_PROCESSING_ENGINE_CREATE_INFO_ARM,
                p_next: std::ptr::null(),
                processing_engine_count: u32::try_from(engines.len()).unwrap_or(u32::MAX),
                p_processing_engines: if engines.is_empty() {
                    std::ptr::null()
                } else {
                    engines.as_ptr()
                },
            });
    let mut neural = pipeline.neural_statistics.map(|allow| {
        dg::DataGraphPipelineNeuralStatisticsCreateInfoArm {
            s_type: dg::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_NEURAL_STATISTICS_CREATE_INFO_ARM,
            p_next: std::ptr::null(),
            allow_neural_statistics: u32::from(allow),
        }
    });
    let mut head: *const std::ffi::c_void = std::ptr::null();
    if let Some(info) = neural.as_mut() {
        info.p_next = head;
        head = std::ptr::from_ref(&*info).cast::<std::ffi::c_void>();
    }
    if let Some(info) = compiler.as_mut() {
        info.p_next = head;
        head = std::ptr::from_ref(&*info).cast::<std::ffi::c_void>();
    }
    if let Some(info) = engine_info.as_mut() {
        info.p_next = head;
        head = std::ptr::from_ref(&*info).cast::<std::ffi::c_void>();
    }
    if let Some(info) = optical_flow.as_mut() {
        info.p_next = head.cast_mut();
        head = std::ptr::from_ref(&*info).cast::<std::ffi::c_void>();
    }
    single_node.p_next = head.cast_mut();
    head = std::ptr::from_ref(&single_node).cast::<std::ffi::c_void>();
    let info = dg::DataGraphPipelineCreateInfoArm {
        s_type: dg::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CREATE_INFO_ARM,
        p_next: head,
        flags: pipeline.flags,
        layout: layout.as_raw(),
        resource_info_count: u32::try_from(resources.len()).map_err(|_| {
            Error::UnsupportedCapture(
                "a data graph pipeline carries more resource infos than replay can express"
                    .to_owned(),
            )
        })?,
        p_resource_infos: if resources.is_empty() {
            std::ptr::null()
        } else {
            resources.as_ptr()
        },
    };
    let mut handle = vk::Pipeline::null();
    let result = unsafe {
        create(
            target.device.handle().as_raw(),
            vk::DeferredOperationKHR::null(),
            target.pipeline_cache,
            1,
            &info,
            std::ptr::null(),
            &mut handle,
        )
    };
    if result != vk::Result::SUCCESS {
        return Err(Error::Vulkan {
            call: "vkCreateDataGraphPipelinesARM",
            source: result,
        });
    }
    Ok(handle)
}

fn compile_execution_graph(
    tables: &PipelineTables,
    linked: &std::collections::BTreeMap<ObjectId, vk::Pipeline>,
    target: &CompileTarget,
    pipeline: &godray_model::vulkan::ExecutionGraphPipeline,
) -> Result<vk::Pipeline, Error> {
    use godray_model::vulkan::execution_graph as eg;
    let create = target
        .execution_graph
        .ok_or(Error::MissingExtension("VK_AMDX_shader_enqueue"))?;
    let entry_points: Vec<CString> = pipeline
        .stages
        .iter()
        .map(|stage| c_string(&stage.entry_point))
        .collect::<Result<_, Error>>()?;
    let node_names: Vec<Option<CString>> = pipeline
        .stages
        .iter()
        .map(|stage| -> Result<Option<CString>, Error> {
            match stage.node.as_ref().and_then(|node| node.name.as_ref()) {
                Some(name) => CString::new(name.as_bytes()).map(Some).map_err(|_| {
                    Error::UnsupportedCapture(
                        "an execution graph stage node name contains an interior null byte"
                            .to_owned(),
                    )
                }),
                None => Ok(None),
            }
        })
        .collect::<Result<_, Error>>()?;
    let specializations: Vec<SpecializationBuild> = pipeline
        .stages
        .iter()
        .map(SpecializationBuild::from)
        .collect();
    let specialization_infos: Vec<Option<vk::SpecializationInfo<'_>>> = specializations
        .iter()
        .map(SpecializationBuild::info)
        .collect();
    let mapping_builds: Vec<Option<crate::mapping::MappingBuild>> = pipeline
        .stages
        .iter()
        .map(|stage| {
            crate::mapping::MappingBuild::build(
                &stage.mappings,
                &tables.ycbcr_conversions,
                target.has_extension("VK_EXT_border_color_swizzle"),
            )
        })
        .collect::<Result<_, Error>>()?;
    let mut stage_robustness: Vec<Option<vk::PipelineRobustnessCreateInfoEXT<'static>>> = pipeline
        .stages
        .iter()
        .map(|stage| {
            if target.supports_robustness() {
                stage.robustness.as_ref().map(robustness_info)
            } else {
                None
            }
        })
        .collect();
    let mut node_infos: Vec<Option<Box<eg::PipelineShaderStageNodeCreateInfoAmdx>>> = pipeline
        .stages
        .iter()
        .enumerate()
        .map(|(index, stage)| {
            stage.node.as_ref().map(|node| {
                Box::new(eg::PipelineShaderStageNodeCreateInfoAmdx {
                    s_type: eg::STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_NODE_CREATE_INFO_AMDX,
                    p_next: std::ptr::null(),
                    p_name: node_names[index]
                        .as_ref()
                        .map_or(std::ptr::null(), |name| name.as_ptr()),
                    index: node.index,
                })
            })
        })
        .collect();
    let mut stages: Vec<vk::PipelineShaderStageCreateInfo> =
        Vec::with_capacity(pipeline.stages.len());
    for (index, stage) in pipeline.stages.iter().enumerate() {
        let module = tables
            .shaders
            .get(&stage.module)
            .copied()
            .ok_or(Error::MissingObject(stage.module.raw()))?;
        let mut info = vk::PipelineShaderStageCreateInfo::default()
            .stage(raw_stage_flags(stage.stage))
            .module(module)
            .name(entry_points[index].as_c_str());
        if let Some(specialization) = specialization_infos[index].as_ref() {
            info = info.specialization_info(specialization);
        }
        let mapping = mapping_builds[index]
            .as_ref()
            .map(|mapping| mapping.as_ptr());
        let mut next = mapping.unwrap_or(std::ptr::null());
        if let Some(robustness) = stage_robustness[index].as_mut() {
            robustness.p_next = next;
            next = std::ptr::from_ref(&*robustness).cast();
        }
        if let Some(node) = node_infos[index].as_mut() {
            node.p_next = next;
            info.p_next = std::ptr::from_ref(&**node).cast();
        } else if !next.is_null() {
            info.p_next = next;
        }
        stages.push(info);
    }
    let library_handles: Vec<vk::Pipeline> = pipeline
        .libraries
        .iter()
        .map(|library| {
            linked
                .get(library)
                .copied()
                .ok_or(Error::MissingObject(library.raw()))
        })
        .collect::<Result<_, Error>>()?;
    let layout = pipeline_layout(tables, pipeline.layout)?;
    let base_pipeline = pipeline
        .base_pipeline
        .map(|base| {
            linked
                .get(&base)
                .copied()
                .ok_or(Error::MissingObject(base.raw()))
        })
        .transpose()?;
    let library_info = if library_handles.is_empty() {
        None
    } else {
        Some(vk::PipelineLibraryCreateInfoKHR::default().libraries(&library_handles))
    };
    let flags2_value = replay_pipeline_flags2(pipeline.flags2, target);
    let mut flags2 = vk::PipelineCreateFlags2CreateInfoKHR::default()
        .flags(vk::PipelineCreateFlags2KHR::from_raw(flags2_value));
    let mut p_next = std::ptr::null();
    if flags2_value != 0 {
        flags2.p_next = p_next;
        p_next = std::ptr::from_ref(&flags2).cast();
    }
    let info = eg::ExecutionGraphPipelineCreateInfoAmdx {
        s_type: eg::STRUCTURE_TYPE_EXECUTION_GRAPH_PIPELINE_CREATE_INFO_AMDX,
        p_next,
        flags: replay_pipeline_flags(pipeline.flags).as_raw(),
        stage_count: u32::try_from(stages.len()).map_err(|_| {
            Error::UnsupportedCapture(
                "an execution graph pipeline carries more stages than replay can express"
                    .to_owned(),
            )
        })?,
        p_stages: if stages.is_empty() {
            std::ptr::null()
        } else {
            stages.as_ptr().cast()
        },
        p_library_info: library_info.as_ref().map_or(std::ptr::null(), |library| {
            std::ptr::from_ref(library).cast()
        }),
        layout: layout.as_raw(),
        base_pipeline_handle: base_pipeline.map_or(0, vk::Pipeline::as_raw),
        base_pipeline_index: -1,
    };
    let mut handle = vk::Pipeline::null();
    let result = unsafe {
        create(
            target.device.handle(),
            target.pipeline_cache,
            1,
            &info,
            std::ptr::null(),
            &mut handle,
        )
    };
    if result != vk::Result::SUCCESS {
        return Err(Error::Vulkan {
            call: "vkCreateExecutionGraphPipelinesAMDX",
            source: result,
        });
    }
    Ok(handle)
}

struct SpecializationBuild {
    entries: Vec<vk::SpecializationMapEntry>,
    data: Vec<u8>,
}

impl SpecializationBuild {
    fn from_specialization(specialization: &godray_model::vulkan::Specialization) -> Self {
        Self {
            entries: specialization
                .constants
                .iter()
                .map(|constant| vk::SpecializationMapEntry {
                    constant_id: constant.id,
                    offset: constant.offset,
                    size: constant.size as usize,
                })
                .collect(),
            data: specialization.data.clone(),
        }
    }

    fn from(stage: &PipelineStage) -> Self {
        Self::from_specialization(&stage.specialization)
    }

    fn info(&self) -> Option<vk::SpecializationInfo<'_>> {
        if self.entries.is_empty() {
            return None;
        }
        Some(
            vk::SpecializationInfo::default()
                .map_entries(&self.entries)
                .data(&self.data),
        )
    }
}

const DYNAMIC_VIEWPORT_WITH_COUNT: u32 = 1_000_267_003;
const DYNAMIC_SCISSOR_WITH_COUNT: u32 = 1_000_267_004;

fn tessellated(pipeline: &GraphicsPipeline) -> bool {
    let tessellation =
        vk::ShaderStageFlags::TESSELLATION_CONTROL | vk::ShaderStageFlags::TESSELLATION_EVALUATION;
    pipeline
        .stages
        .iter()
        .any(|stage| tessellation.as_raw() & stage.stage != 0)
}

fn mesh_shaded(pipeline: &GraphicsPipeline) -> bool {
    let mesh = vk::ShaderStageFlags::TASK_EXT.as_raw() | vk::ShaderStageFlags::MESH_EXT.as_raw();
    pipeline.stages.iter().any(|stage| mesh & stage.stage != 0)
}

fn stencil_state(state: &StencilOpState) -> vk::StencilOpState {
    vk::StencilOpState::default()
        .fail_op(vk::StencilOp::from_raw(state.fail_op as i32))
        .pass_op(vk::StencilOp::from_raw(state.pass_op as i32))
        .depth_fail_op(vk::StencilOp::from_raw(state.depth_fail_op as i32))
        .compare_op(vk::CompareOp::from_raw(state.compare_op as i32))
        .compare_mask(state.compare_mask)
        .write_mask(state.write_mask)
        .reference(state.reference)
}
