use std::collections::{BTreeMap, BTreeSet};

use godray_core::ObjectId;
use godray_model::metal as md;
use godray_shader::BindingKind;
use godray_shader::dxbc::reflect::Reflection;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShaderAccess {
    pub writable_buffers: BTreeSet<u32>,
    pub writable_textures: BTreeSet<u32>,
}

impl ShaderAccess {
    pub fn from_access(access: &godray_shader::access::AccessSet) -> Self {
        let mut result = Self::default();
        for binding in &access.writes {
            match binding.class {
                godray_shader::access::BindingClass::Buffer => {
                    result.writable_buffers.insert(binding.binding);
                }
                godray_shader::access::BindingClass::Texture => {
                    result.writable_textures.insert(binding.binding);
                }
                godray_shader::access::BindingClass::ConstantBuffer
                | godray_shader::access::BindingClass::ShaderResource
                | godray_shader::access::BindingClass::UnorderedAccess => {}
            }
        }
        result
    }

    pub fn from_reflection(reflection: &Reflection) -> Self {
        let mut access = Self::default();
        for binding in &reflection.bindings {
            let count = binding.count.max(1);
            let range = binding.register..binding.register.saturating_add(count);
            match binding.kind {
                BindingKind::StorageBuffer { read_only: false } => {
                    access.writable_buffers.extend(range);
                }
                BindingKind::StorageImage { read_only: false } => {
                    access.writable_textures.extend(range);
                }
                _ => {}
            }
        }
        access
    }
}

pub fn function_access(
    library: &md::Library,
    function: &md::Function,
) -> Option<godray_shader::access::AccessSet> {
    if library.metadata_only() {
        return None;
    }
    if library.source {
        let source = std::str::from_utf8(&library.data).ok()?;
        let options = crate::msl_compile_options(library);
        godray_shader::access::msl(source, &function.name, &options)
    } else {
        godray_shader::access::metallib(&library.data, &function.name)
    }
}

pub fn shader_access(library: &md::Library, function: &md::Function) -> Option<ShaderAccess> {
    if library.metadata_only() {
        return None;
    }
    if library.source {
        let source = std::str::from_utf8(&library.data).ok()?;
        let options = crate::msl_compile_options(library);
        let reflection = godray_shader::msl::reflection(source, &function.name, &options)
            .ok()
            .flatten()?;
        let access = godray_shader::access::msl(source, &function.name, &options)
            .filter(|access| access.complete);
        return Some(
            access
                .as_ref()
                .map(ShaderAccess::from_access)
                .unwrap_or_else(|| ShaderAccess::from_reflection(&reflection)),
        );
    }
    let reflection = godray_shader::metallib::reflection(&library.data, &function.name)
        .ok()
        .flatten()?;
    let access = godray_shader::access::metallib(&library.data, &function.name)
        .filter(|access| access.complete);
    Some(
        access
            .as_ref()
            .map(ShaderAccess::from_access)
            .unwrap_or_else(|| ShaderAccess::from_reflection(&reflection)),
    )
}

#[derive(Clone, Debug, Default)]
pub struct Bindings {
    pub buffers: BTreeMap<u32, ObjectId>,
    pub textures: BTreeMap<u32, ObjectId>,
}

impl Bindings {
    fn clear(&mut self) {
        self.buffers.clear();
        self.textures.clear();
    }

    fn overlay(&mut self, state: &md::ArgumentTableState) {
        for (index, binding) in &state.buffers {
            match binding {
                md::ArgumentBufferBinding::Cleared => {
                    self.buffers.remove(index);
                }
                md::ArgumentBufferBinding::Resource { resource } => {
                    self.buffers.insert(*index, *resource);
                }
                md::ArgumentBufferBinding::Address { buffer, .. } => {
                    self.buffers.insert(*index, *buffer);
                }
            }
        }
        for (index, texture) in &state.textures {
            match texture {
                Some(texture) => {
                    self.textures.insert(*index, *texture);
                }
                None => {
                    self.textures.remove(index);
                }
            }
        }
    }
}

pub struct AccessContext<'a> {
    pub resources: &'a BTreeMap<ObjectId, md::ResourceKind>,
    pub functions: &'a BTreeMap<ObjectId, Option<ShaderAccess>>,
    pub render_pipelines: &'a BTreeMap<ObjectId, md::RenderPipelineDesc>,
    pub compute_pipelines: &'a BTreeMap<ObjectId, md::ComputePipelineDesc>,
    pub machine_learning_pipelines: &'a BTreeMap<ObjectId, md::MachineLearningPipelineDesc>,
    pub indirect_commands: &'a BTreeMap<ObjectId, BTreeMap<u32, Vec<md::IndirectCommand>>>,
    pub contents: &'a BTreeMap<ObjectId, Vec<u8>>,
    pub views: &'a BTreeMap<ObjectId, md::TextureViewDesc>,
}

impl AccessContext<'_> {
    fn resolve(&self, resource: ObjectId) -> ObjectId {
        match self.views.get(&resource).map(|view| &view.source) {
            Some(md::TextureViewSource::Texture { texture, .. }) => *texture,
            Some(md::TextureViewSource::Buffer { buffer, .. }) => *buffer,
            None => resource,
        }
    }

    fn texture_shader_writable(&self, resource: ObjectId) -> bool {
        let resource = self.resolve(resource);
        match self.resources.get(&resource) {
            Some(md::ResourceKind::Texture(desc)) => {
                desc.usage == 0 || desc.usage & md::TEXTURE_USAGE_SHADER_WRITE != 0
            }
            _ => true,
        }
    }
}

const STAGE_VERTEX: usize = 0;
const STAGE_FRAGMENT: usize = 1;
const STAGE_TILE: usize = 2;
const STAGE_OBJECT: usize = 3;
const STAGE_MESH: usize = 4;
const RENDER_STAGES: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encoder {
    None,
    Render,
    Compute,
    Blit,
    Other,
}

struct State {
    kind: Encoder,
    render_pipeline: Option<ObjectId>,
    compute_pipeline: Option<ObjectId>,
    machine_learning_pipeline: Option<ObjectId>,
    render_bindings: [Bindings; RENDER_STAGES],
    compute_bindings: Bindings,
    machine_learning_bindings: Bindings,
    argument_tables: BTreeMap<ObjectId, md::ArgumentTableState>,
    render_argument_tables: [Option<ObjectId>; RENDER_STAGES],
    compute_argument_table: Option<ObjectId>,
    machine_learning_argument_table: Option<ObjectId>,
}

impl State {
    fn new() -> Self {
        Self {
            kind: Encoder::None,
            render_pipeline: None,
            compute_pipeline: None,
            machine_learning_pipeline: None,
            render_bindings: std::array::from_fn(|_| Bindings::default()),
            compute_bindings: Bindings::default(),
            machine_learning_bindings: Bindings::default(),
            argument_tables: BTreeMap::new(),
            render_argument_tables: [None; RENDER_STAGES],
            compute_argument_table: None,
            machine_learning_argument_table: None,
        }
    }

    fn reset_render(&mut self) {
        self.kind = Encoder::Render;
        self.render_pipeline = None;
        for bindings in &mut self.render_bindings {
            bindings.clear();
        }
        self.render_argument_tables = [None; RENDER_STAGES];
    }

    fn reset_compute(&mut self) {
        self.kind = Encoder::Compute;
        self.compute_pipeline = None;
        self.compute_bindings.clear();
        self.compute_argument_table = None;
    }

    fn reset_machine_learning(&mut self) {
        self.kind = Encoder::Other;
        self.machine_learning_pipeline = None;
        self.machine_learning_bindings.clear();
        self.machine_learning_argument_table = None;
    }

    fn end_encoding(&mut self) {
        self.kind = Encoder::None;
        self.render_pipeline = None;
        self.compute_pipeline = None;
        self.machine_learning_pipeline = None;
        for bindings in &mut self.render_bindings {
            bindings.clear();
        }
        self.compute_bindings.clear();
        self.machine_learning_bindings.clear();
        self.render_argument_tables = [None; RENDER_STAGES];
        self.compute_argument_table = None;
        self.machine_learning_argument_table = None;
    }

    fn render_effective(&self, stage: usize) -> Bindings {
        let mut bindings = self.render_bindings[stage].clone();
        if let Some(table) = self.render_argument_tables[stage]
            && let Some(state) = self.argument_tables.get(&table)
        {
            bindings.overlay(state);
        }
        bindings
    }

    fn compute_effective(&self) -> Bindings {
        let mut bindings = self.compute_bindings.clone();
        if let Some(table) = self.compute_argument_table
            && let Some(state) = self.argument_tables.get(&table)
        {
            bindings.overlay(state);
        }
        bindings
    }

    fn machine_learning_effective(&self) -> Bindings {
        let mut bindings = self.machine_learning_bindings.clone();
        if let Some(table) = self.machine_learning_argument_table
            && let Some(state) = self.argument_tables.get(&table)
        {
            bindings.overlay(state);
        }
        bindings
    }
}

fn mark_write(context: &AccessContext<'_>, out: &mut BTreeSet<ObjectId>, resource: ObjectId) {
    let resource = context.resolve(resource);
    if !resource.is_none() {
        out.insert(resource);
    }
}

fn mark_binding_writes(
    context: &AccessContext<'_>,
    function: Option<ObjectId>,
    bindings: &Bindings,
    out: &mut BTreeSet<ObjectId>,
) {
    let Some(function) = function else {
        return;
    };
    match context.functions.get(&function) {
        Some(Some(access)) => {
            for index in &access.writable_buffers {
                if let Some(resource) = bindings.buffers.get(index) {
                    mark_write(context, out, *resource);
                }
            }
            for index in &access.writable_textures {
                if let Some(resource) = bindings.textures.get(index) {
                    mark_write(context, out, *resource);
                }
            }
        }
        Some(None) | None => {
            for resource in bindings.buffers.values() {
                mark_write(context, out, *resource);
            }
            for resource in bindings.textures.values() {
                if context.texture_shader_writable(*resource) {
                    mark_write(context, out, *resource);
                }
            }
        }
    }
}

fn render_pipeline_functions(
    context: &AccessContext<'_>,
    pipeline: Option<ObjectId>,
    tile: bool,
) -> Vec<(usize, ObjectId)> {
    let Some(pipeline) = pipeline else {
        return Vec::new();
    };
    let Some(desc) = context.render_pipelines.get(&pipeline) else {
        return Vec::new();
    };
    match desc {
        md::RenderPipelineDesc::Vertex(desc) if !tile => {
            let mut functions = vec![(STAGE_VERTEX, desc.vertex_function)];
            if let Some(fragment) = desc.fragment_function {
                functions.push((STAGE_FRAGMENT, fragment));
            }
            functions
        }
        md::RenderPipelineDesc::Mesh(desc) if !tile => {
            let mut functions = Vec::new();
            if let Some(object) = desc.object_function {
                functions.push((STAGE_OBJECT, object));
            }
            if let Some(mesh) = desc.mesh_function {
                functions.push((STAGE_MESH, mesh));
            }
            if let Some(fragment) = desc.fragment_function {
                functions.push((STAGE_FRAGMENT, fragment));
            }
            functions
        }
        md::RenderPipelineDesc::Tile(desc) if tile => vec![(STAGE_TILE, desc.tile_function)],
        _ => Vec::new(),
    }
}

fn mark_render_draw_writes(
    context: &AccessContext<'_>,
    state: &State,
    tile: bool,
    out: &mut BTreeSet<ObjectId>,
) {
    if state.render_pipeline.is_none() {
        return;
    }
    for (stage, function) in render_pipeline_functions(context, state.render_pipeline, tile) {
        let bindings = state.render_effective(stage);
        mark_binding_writes(context, Some(function), &bindings, out);
    }
}

fn mark_compute_dispatch_writes(
    context: &AccessContext<'_>,
    state: &State,
    out: &mut BTreeSet<ObjectId>,
) {
    let Some(pipeline) = state.compute_pipeline else {
        return;
    };
    let Some(desc) = context.compute_pipelines.get(&pipeline) else {
        return;
    };
    let bindings = state.compute_effective();
    mark_binding_writes(context, Some(desc.function), &bindings, out);
}

fn mark_machine_learning_writes(
    context: &AccessContext<'_>,
    state: &State,
    out: &mut BTreeSet<ObjectId>,
) {
    let Some(pipeline_id) = state.machine_learning_pipeline else {
        return;
    };
    let Some(pipeline) = context.machine_learning_pipelines.get(&pipeline_id) else {
        return;
    };
    let bindings = state.machine_learning_effective();
    for (index, binding) in &bindings.buffers {
        let Some(descriptor) = pipeline
            .bindings
            .iter()
            .find(|candidate| candidate.index == *index)
        else {
            mark_write(context, out, *binding);
            continue;
        };
        if descriptor.access == 0 {
            continue;
        }
        mark_write(context, out, *binding);
    }
    for texture in bindings.textures.values() {
        mark_write(context, out, *texture);
    }
}

fn indirect_range_bytes(
    context: &AccessContext<'_>,
    buffer: ObjectId,
    offset: u64,
) -> Option<(u32, u32)> {
    let data = context.contents.get(&buffer)?;
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(8)?;
    let bytes = data.get(start..end)?;
    Some((
        u32::from_le_bytes(bytes[0..4].try_into().ok()?),
        u32::from_le_bytes(bytes[4..8].try_into().ok()?),
    ))
}

fn mark_indirect_slot_writes(
    context: &AccessContext<'_>,
    state: &State,
    buffer: ObjectId,
    commands: &[md::IndirectCommand],
    out: &mut BTreeSet<ObjectId>,
) {
    let Some(md::ResourceKind::IndirectCommandBuffer(desc)) = context.resources.get(&buffer) else {
        return;
    };
    if desc.compute() {
        let mut pipeline = if desc.inherit_pipeline_state {
            state.compute_pipeline
        } else {
            None
        };
        let mut bindings = if desc.inherit_buffers {
            state.compute_effective()
        } else {
            Bindings::default()
        };
        for command in commands {
            let md::IndirectCommand::Compute(command) = command else {
                continue;
            };
            match command {
                md::IndirectComputeCommand::SetComputePipelineState(value) => pipeline = *value,
                md::IndirectComputeCommand::SetKernelBuffer {
                    index, resource, ..
                }
                | md::IndirectComputeCommand::SetKernelBufferStride {
                    index, resource, ..
                } => {
                    if let Some(resource) = resource {
                        bindings.buffers.insert(*index, *resource);
                    } else {
                        bindings.buffers.remove(index);
                    }
                }
                md::IndirectComputeCommand::Reset => {
                    if desc.inherit_pipeline_state {
                        pipeline = state.compute_pipeline;
                    } else {
                        pipeline = None;
                    }
                    if desc.inherit_buffers {
                        bindings = state.compute_effective();
                    } else {
                        bindings.clear();
                    }
                }
                md::IndirectComputeCommand::DispatchThreadgroups { .. }
                | md::IndirectComputeCommand::DispatchThreads { .. } => {
                    let function = pipeline
                        .and_then(|id| context.compute_pipelines.get(&id))
                        .map(|desc| desc.function);
                    mark_binding_writes(context, function, &bindings, out);
                }
                _ => {}
            }
        }
    } else {
        let mut pipeline = if desc.inherit_pipeline_state {
            state.render_pipeline
        } else {
            None
        };
        let mut bindings: [Bindings; RENDER_STAGES] = if desc.inherit_buffers {
            std::array::from_fn(|stage| state.render_effective(stage))
        } else {
            std::array::from_fn(|_| Bindings::default())
        };
        for command in commands {
            let md::IndirectCommand::Render(command) = command else {
                continue;
            };
            match command {
                md::IndirectRenderCommand::SetRenderPipelineState(value) => pipeline = *value,
                md::IndirectRenderCommand::SetVertexBuffer {
                    index, resource, ..
                }
                | md::IndirectRenderCommand::SetVertexBufferStride {
                    index, resource, ..
                } => {
                    if let Some(resource) = resource {
                        bindings[STAGE_VERTEX].buffers.insert(*index, *resource);
                    } else {
                        bindings[STAGE_VERTEX].buffers.remove(index);
                    }
                }
                md::IndirectRenderCommand::SetFragmentBuffer {
                    index, resource, ..
                } => {
                    if let Some(resource) = resource {
                        bindings[STAGE_FRAGMENT].buffers.insert(*index, *resource);
                    } else {
                        bindings[STAGE_FRAGMENT].buffers.remove(index);
                    }
                }
                md::IndirectRenderCommand::SetObjectBuffer {
                    index, resource, ..
                } => {
                    if let Some(resource) = resource {
                        bindings[STAGE_OBJECT].buffers.insert(*index, *resource);
                    } else {
                        bindings[STAGE_OBJECT].buffers.remove(index);
                    }
                }
                md::IndirectRenderCommand::SetMeshBuffer {
                    index, resource, ..
                } => {
                    if let Some(resource) = resource {
                        bindings[STAGE_MESH].buffers.insert(*index, *resource);
                    } else {
                        bindings[STAGE_MESH].buffers.remove(index);
                    }
                }
                md::IndirectRenderCommand::Reset => {
                    pipeline = if desc.inherit_pipeline_state {
                        state.render_pipeline
                    } else {
                        None
                    };
                    bindings = if desc.inherit_buffers {
                        std::array::from_fn(|stage| state.render_effective(stage))
                    } else {
                        std::array::from_fn(|_| Bindings::default())
                    };
                }
                md::IndirectRenderCommand::DrawPrimitives(_)
                | md::IndirectRenderCommand::DrawIndexedPrimitives(_)
                | md::IndirectRenderCommand::DrawPatches(_)
                | md::IndirectRenderCommand::DrawIndexedPatches(_)
                | md::IndirectRenderCommand::DrawMeshThreadgroups { .. }
                | md::IndirectRenderCommand::DrawMeshThreads { .. } => {
                    for (stage, function) in render_pipeline_functions(context, pipeline, false) {
                        mark_binding_writes(context, Some(function), &bindings[stage], out);
                    }
                }
                _ => {}
            }
        }
    }
}

fn mark_indirect_command_writes(
    context: &AccessContext<'_>,
    state: &State,
    buffer: ObjectId,
    range: &md::IndirectRange,
    out: &mut BTreeSet<ObjectId>,
) {
    let slots = context.indirect_commands.get(&buffer);
    let bounds = match range {
        md::IndirectRange::Range { location, length } => {
            Some((*location, location.saturating_add(*length)))
        }
        md::IndirectRange::Buffer {
            buffer: range_buffer,
            offset,
        } => indirect_range_bytes(context, *range_buffer, *offset)
            .map(|(location, length)| (location, location.saturating_add(length))),
    };
    let Some(slots) = slots else {
        return;
    };
    for (&slot, commands) in slots {
        if bounds.is_some_and(|(start, end)| slot < start || slot >= end) {
            continue;
        }
        mark_indirect_slot_writes(context, state, buffer, commands, out);
    }
}

pub fn collect_command_writes(
    context: &AccessContext<'_>,
    commands: &[md::Command],
    out: &mut BTreeSet<ObjectId>,
) {
    let mut state = State::new();
    for command in commands {
        match command {
            md::Command::BeginRenderPass(desc) => {
                state.reset_render();
                for attachment in desc.color_attachments.iter().flatten() {
                    mark_write(context, out, attachment.texture);
                    if let Some(resolve) = attachment.resolve_texture {
                        mark_write(context, out, resolve);
                    }
                }
                if let Some(attachment) = &desc.depth_attachment {
                    mark_write(context, out, attachment.texture);
                    if let Some(resolve) = attachment.resolve_texture {
                        mark_write(context, out, resolve);
                    }
                }
                if let Some(attachment) = &desc.stencil_attachment {
                    mark_write(context, out, attachment.texture);
                    if let Some(resolve) = attachment.resolve_texture {
                        mark_write(context, out, resolve);
                    }
                }
                if let Some(buffer) = desc.visibility_result_buffer {
                    mark_write(context, out, buffer);
                }
            }
            md::Command::BeginCompute => state.reset_compute(),
            md::Command::BeginBlit => {
                state.kind = Encoder::Blit;
                state.compute_pipeline = None;
                state.compute_bindings.clear();
                state.compute_argument_table = None;
            }
            md::Command::BeginAccelerationStructure => state.kind = Encoder::Other,
            md::Command::BeginMachineLearning => state.reset_machine_learning(),
            md::Command::EndEncoding => state.end_encoding(),
            md::Command::SetRenderPipelineState(pipeline) => state.render_pipeline = *pipeline,
            md::Command::SetComputePipelineState(pipeline) => state.compute_pipeline = *pipeline,
            md::Command::SetMachineLearningPipelineState(pipeline) => {
                state.machine_learning_pipeline = *pipeline;
            }
            md::Command::SetVertexBuffer {
                index, resource, ..
            } => {
                set_binding(
                    &mut state.render_bindings[STAGE_VERTEX].buffers,
                    *index,
                    *resource,
                );
            }
            md::Command::SetFragmentBuffer {
                index, resource, ..
            } => {
                set_binding(
                    &mut state.render_bindings[STAGE_FRAGMENT].buffers,
                    *index,
                    *resource,
                );
            }
            md::Command::SetObjectBuffer {
                index, resource, ..
            } => {
                set_binding(
                    &mut state.render_bindings[STAGE_OBJECT].buffers,
                    *index,
                    *resource,
                );
            }
            md::Command::SetMeshBuffer {
                index, resource, ..
            } => {
                set_binding(
                    &mut state.render_bindings[STAGE_MESH].buffers,
                    *index,
                    *resource,
                );
            }
            md::Command::SetTileBuffer {
                index, resource, ..
            } => {
                set_binding(
                    &mut state.render_bindings[STAGE_TILE].buffers,
                    *index,
                    *resource,
                );
            }
            md::Command::SetComputeBuffer {
                index, resource, ..
            } => {
                set_binding(&mut state.compute_bindings.buffers, *index, *resource);
            }
            md::Command::SetVertexTexture { index, texture } => {
                set_binding(
                    &mut state.render_bindings[STAGE_VERTEX].textures,
                    *index,
                    *texture,
                );
            }
            md::Command::SetFragmentTexture { index, texture } => {
                set_binding(
                    &mut state.render_bindings[STAGE_FRAGMENT].textures,
                    *index,
                    *texture,
                );
            }
            md::Command::SetObjectTexture { index, texture } => {
                set_binding(
                    &mut state.render_bindings[STAGE_OBJECT].textures,
                    *index,
                    *texture,
                );
            }
            md::Command::SetMeshTexture { index, texture } => {
                set_binding(
                    &mut state.render_bindings[STAGE_MESH].textures,
                    *index,
                    *texture,
                );
            }
            md::Command::SetTileTexture { index, texture } => {
                set_binding(
                    &mut state.render_bindings[STAGE_TILE].textures,
                    *index,
                    *texture,
                );
            }
            md::Command::SetComputeTexture { index, texture } => {
                set_binding(&mut state.compute_bindings.textures, *index, *texture);
            }
            md::Command::SetRenderArgumentTable { stages, table } => {
                for (stage, slot) in state.render_argument_tables.iter_mut().enumerate() {
                    if *stages & (1 << stage) != 0 {
                        *slot = Some(*table);
                    }
                }
            }
            md::Command::SetComputeArgumentTable(table) => state.compute_argument_table = *table,
            md::Command::SetMachineLearningArgumentTable(table) => {
                state.machine_learning_argument_table = *table;
            }
            md::Command::SetArgumentTableState {
                table,
                state: table_state,
            } => {
                state.argument_tables.insert(*table, table_state.clone());
            }
            md::Command::DrawPrimitives(_)
            | md::Command::DrawIndexedPrimitives(_)
            | md::Command::DrawPatches(_)
            | md::Command::DrawIndexedPatches(_)
            | md::Command::DrawPrimitivesIndirect { .. }
            | md::Command::DrawIndexedPrimitivesIndirect { .. }
            | md::Command::DrawMeshThreadgroups { .. }
            | md::Command::DrawMeshThreads { .. }
            | md::Command::DrawMeshThreadgroupsIndirect { .. } => {
                mark_render_draw_writes(context, &state, false, out);
            }
            md::Command::DispatchThreadsPerTile { .. } => {
                mark_render_draw_writes(context, &state, true, out);
            }
            md::Command::DispatchThreadgroups { .. }
            | md::Command::DispatchThreads { .. }
            | md::Command::DispatchThreadgroupsIndirect { .. }
            | md::Command::DispatchThreadsIndirect { .. } => {
                mark_compute_dispatch_writes(context, &state, out);
            }
            md::Command::DispatchNetwork { intermediates_heap } => {
                mark_write(context, out, *intermediates_heap);
                mark_machine_learning_writes(context, &state, out);
            }
            md::Command::ExecuteIndirect { buffer, range } => {
                mark_indirect_command_writes(context, &state, *buffer, range, out);
            }
            md::Command::CopyBufferToBuffer { destination, .. }
            | md::Command::CopyTextureToTexture { destination, .. }
            | md::Command::CopyTextureToBuffer { destination, .. }
            | md::Command::CopyBufferToTexture { destination, .. }
            | md::Command::CopyTextureWhole { destination, .. }
            | md::Command::CopyTextureSlices { destination, .. }
            | md::Command::CopyTensor { destination, .. } => {
                mark_write(context, out, *destination);
            }
            md::Command::FillBuffer { buffer, .. } => mark_write(context, out, *buffer),
            md::Command::GenerateMipmaps { texture } => mark_write(context, out, *texture),
            md::Command::BuildAccelerationStructure {
                destination,
                scratch_buffer,
                ..
            } => {
                mark_write(context, out, *destination);
                mark_write(context, out, *scratch_buffer);
            }
            md::Command::RefitAccelerationStructure {
                source,
                destination,
                scratch_buffer,
                ..
            } => {
                mark_write(context, out, destination.unwrap_or(*source));
                if let Some(scratch_buffer) = scratch_buffer {
                    mark_write(context, out, *scratch_buffer);
                }
            }
            md::Command::CopyAccelerationStructure { destination, .. }
            | md::Command::CopyAndCompactAccelerationStructure { destination, .. }
            | md::Command::WriteCompactedAccelerationStructureSize {
                buffer: destination,
                ..
            } => mark_write(context, out, *destination),
            _ => {}
        }
    }
}

fn set_binding(map: &mut BTreeMap<u32, ObjectId>, index: u32, resource: Option<ObjectId>) {
    match resource {
        Some(resource) if !resource.is_none() => {
            map.insert(index, resource);
        }
        _ => {
            map.remove(&index);
        }
    }
}
