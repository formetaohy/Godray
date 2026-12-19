use std::collections::{BTreeMap, BTreeSet};

use lampas_core::ObjectId;
use lampas_model::metal as md;
use lampas_shader::BindingKind;
use lampas_shader::dxbc::reflect::Reflection;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShaderAccess {
    pub writable_buffers: BTreeSet<u32>,
    pub writable_textures: BTreeSet<u32>,
}

impl ShaderAccess {
    pub fn from_access(access: &lampas_shader::access::AccessSet) -> Self {
        let mut result = Self::default();
        for binding in &access.writes {
            match binding.class {
                lampas_shader::access::BindingClass::Buffer => {
                    result.writable_buffers.insert(binding.binding);
                }
                lampas_shader::access::BindingClass::Texture => {
                    result.writable_textures.insert(binding.binding);
                }
                lampas_shader::access::BindingClass::ConstantBuffer
                | lampas_shader::access::BindingClass::ShaderResource
                | lampas_shader::access::BindingClass::UnorderedAccess => {}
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
) -> Option<lampas_shader::access::AccessSet> {
    if library.metadata_only() {
        return None;
    }
    if library.source {
        let source = std::str::from_utf8(&library.data).ok()?;
        let options = crate::msl_compile_options(library);
        lampas_shader::access::msl(source, &function.name, &options)
    } else {
        lampas_shader::access::metallib(&library.data, &function.name)
    }
}

pub fn shader_access(library: &md::Library, function: &md::Function) -> Option<ShaderAccess> {
    if library.metadata_only() {
        return None;
    }
    if library.source {
        let source = std::str::from_utf8(&library.data).ok()?;
        let options = crate::msl_compile_options(library);
        let reflection = lampas_shader::msl::reflection(source, &function.name, &options)
            .ok()
            .flatten()?;
        let access = lampas_shader::access::msl(source, &function.name, &options)
            .filter(|access| access.complete);
        return Some(
            access
                .as_ref()
                .map(ShaderAccess::from_access)
                .unwrap_or_else(|| ShaderAccess::from_reflection(&reflection)),
        );
    }
    let reflection = lampas_shader::metallib::reflection(&library.data, &function.name)
        .ok()
        .flatten()?;
    let access = lampas_shader::access::metallib(&library.data, &function.name)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn id(raw: u32) -> ObjectId {
        ObjectId::from_raw(raw)
    }

    fn buffer_kind() -> md::ResourceKind {
        md::ResourceKind::Buffer(md::BufferDesc {
            length: 256,
            options: 0,
        })
    }

    fn texture_kind(usage: u64) -> md::ResourceKind {
        md::ResourceKind::Texture(md::TextureDesc {
            texture_type: crate::layout::TEXTURE_TYPE_2D,
            pixel_format: 0,
            width: 16,
            height: 16,
            depth: 1,
            mipmap_level_count: 1,
            sample_count: 1,
            array_length: 1,
            usage,
            options: 0,
        })
    }

    fn compute_pipeline(function: u32) -> md::ComputePipelineDesc {
        md::ComputePipelineDesc {
            function: id(function),
        }
    }

    fn indirect_buffer_kind(
        compute: bool,
        inherit_pipeline: bool,
        inherit_buffers: bool,
    ) -> md::ResourceKind {
        md::ResourceKind::IndirectCommandBuffer(md::IndirectCommandBufferDesc {
            command_types: if compute {
                md::INDIRECT_COMMAND_CONCURRENT_DISPATCH
            } else {
                0
            },
            inherit_pipeline_state: inherit_pipeline,
            inherit_buffers,
            inherit_depth_stencil_state: false,
            inherit_depth_bias: false,
            inherit_depth_clip_mode: false,
            inherit_cull_mode: false,
            inherit_front_facing_winding: false,
            inherit_triangle_fill_mode: false,
            max_command_count: 4,
            max_vertex_buffer_bind_count: 0,
            max_fragment_buffer_bind_count: 0,
            max_kernel_buffer_bind_count: 4,
            max_kernel_threadgroup_memory_bind_count: 0,
            max_object_buffer_bind_count: 0,
            max_mesh_buffer_bind_count: 0,
            max_object_threadgroup_memory_bind_count: 0,
            support_ray_tracing: false,
            support_dynamic_attribute_stride: false,
            support_color_attachment_mapping: false,
            options: 0,
        })
    }

    struct Fixture {
        resources: BTreeMap<ObjectId, md::ResourceKind>,
        functions: BTreeMap<ObjectId, Option<ShaderAccess>>,
        render_pipelines: BTreeMap<ObjectId, md::RenderPipelineDesc>,
        compute_pipelines: BTreeMap<ObjectId, md::ComputePipelineDesc>,
        machine_learning_pipelines: BTreeMap<ObjectId, md::MachineLearningPipelineDesc>,
        indirect_commands: BTreeMap<ObjectId, BTreeMap<u32, Vec<md::IndirectCommand>>>,
        contents: BTreeMap<ObjectId, Vec<u8>>,
        views: BTreeMap<ObjectId, md::TextureViewDesc>,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                resources: BTreeMap::new(),
                functions: BTreeMap::new(),
                render_pipelines: BTreeMap::new(),
                compute_pipelines: BTreeMap::new(),
                machine_learning_pipelines: BTreeMap::new(),
                indirect_commands: BTreeMap::new(),
                contents: BTreeMap::new(),
                views: BTreeMap::new(),
            }
        }

        fn context(&self) -> AccessContext<'_> {
            AccessContext {
                resources: &self.resources,
                functions: &self.functions,
                render_pipelines: &self.render_pipelines,
                compute_pipelines: &self.compute_pipelines,
                machine_learning_pipelines: &self.machine_learning_pipelines,
                indirect_commands: &self.indirect_commands,
                contents: &self.contents,
                views: &self.views,
            }
        }

        fn writes(&self, commands: &[md::Command]) -> BTreeSet<ObjectId> {
            let mut writes = BTreeSet::new();
            collect_command_writes(&self.context(), commands, &mut writes);
            writes
        }
    }

    #[test]
    fn shader_access_reads_writable_bindings_from_msl_source() {
        let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void shade(
    device float* output [[buffer(0)]],
    const device float* input [[buffer(1)]],
    constant float* params [[buffer(2)]],
    texture2d<float, access::read_write> image [[texture(0)]],
    texture2d<float, access::sample> sampled [[texture(1)]],
    uint gid [[thread_position_in_grid]])
{
    output[gid] = input[gid] + params[0] + image.read(gid) + sampled.read(gid);
}
"#;
        let library = md::Library {
            source: true,
            data: source.as_bytes().to_vec(),
            library_type: md::LIBRARY_TYPE_EXECUTABLE,
            install_name: None,
            dynamic_libraries: Vec::new(),
            compile_options: md::CompileOptions::default(),
        };
        let function = md::Function {
            library: id(1),
            name: "shade".to_owned(),
        };
        let access = shader_access(&library, &function).expect("shader reflection resolves");
        assert_eq!(access.writable_buffers, BTreeSet::from([0]));
        assert!(access.writable_textures.is_empty());
    }

    #[test]
    fn shader_access_tracks_msl_texture_write_methods() {
        let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void shade(texture2d<float, access::read_write> image [[texture(0)]], uint2 gid [[thread_position_in_grid]])
{
    image.write(float4(1.0), gid);
}
"#;
        let library = md::Library {
            source: true,
            data: source.as_bytes().to_vec(),
            library_type: md::LIBRARY_TYPE_EXECUTABLE,
            install_name: None,
            dynamic_libraries: Vec::new(),
            compile_options: md::CompileOptions::default(),
        };
        let function = md::Function {
            library: id(1),
            name: "shade".to_owned(),
        };
        let access = shader_access(&library, &function).expect("shader reflection resolves");
        assert!(access.writable_buffers.is_empty());
        assert_eq!(access.writable_textures, BTreeSet::from([0]));
    }

    #[test]
    fn shader_writes_follow_function_reflection_and_bound_resources() {
        let mut fixture = Fixture::new();
        for resource in [100, 101] {
            fixture.resources.insert(id(resource), buffer_kind());
        }
        fixture
            .resources
            .insert(id(200), texture_kind(md::TEXTURE_USAGE_SHADER_READ));
        fixture
            .resources
            .insert(id(201), texture_kind(md::TEXTURE_USAGE_SHADER_WRITE));
        fixture.functions.insert(
            id(10),
            Some(ShaderAccess {
                writable_buffers: BTreeSet::from([1]),
                writable_textures: BTreeSet::from([1]),
            }),
        );
        fixture
            .compute_pipelines
            .insert(id(20), compute_pipeline(10));
        let bindings = vec![
            md::Command::SetComputePipelineState(Some(id(20))),
            md::Command::SetComputeBuffer {
                index: 0,
                resource: Some(id(100)),
                offset: 0,
            },
            md::Command::SetComputeBuffer {
                index: 1,
                resource: Some(id(101)),
                offset: 0,
            },
            md::Command::SetComputeTexture {
                index: 0,
                texture: Some(id(200)),
            },
            md::Command::SetComputeTexture {
                index: 1,
                texture: Some(id(201)),
            },
        ];
        assert!(fixture.writes(&bindings).is_empty());
        let mut commands = bindings;
        commands.push(md::Command::DispatchThreadgroups {
            groups: [1, 1, 1],
            threads_per_threadgroup: [1, 1, 1],
        });
        assert_eq!(
            fixture.writes(&commands),
            BTreeSet::from([id(101), id(201)])
        );
    }

    #[test]
    fn unknown_reflection_keeps_conservative_buffer_and_texture_capability_roles() {
        let mut fixture = Fixture::new();
        for resource in [100, 101] {
            fixture.resources.insert(id(resource), buffer_kind());
        }
        fixture
            .resources
            .insert(id(200), texture_kind(md::TEXTURE_USAGE_SHADER_READ));
        fixture
            .resources
            .insert(id(201), texture_kind(md::TEXTURE_USAGE_SHADER_WRITE));
        fixture
            .compute_pipelines
            .insert(id(20), compute_pipeline(10));
        let commands = vec![
            md::Command::SetComputePipelineState(Some(id(20))),
            md::Command::SetComputeBuffer {
                index: 0,
                resource: Some(id(100)),
                offset: 0,
            },
            md::Command::SetComputeBuffer {
                index: 1,
                resource: Some(id(101)),
                offset: 0,
            },
            md::Command::SetComputeTexture {
                index: 0,
                texture: Some(id(200)),
            },
            md::Command::SetComputeTexture {
                index: 1,
                texture: Some(id(201)),
            },
            md::Command::DispatchThreadgroups {
                groups: [1, 1, 1],
                threads_per_threadgroup: [1, 1, 1],
            },
        ];
        assert_eq!(
            fixture.writes(&commands),
            BTreeSet::from([id(100), id(101), id(201)])
        );
    }

    #[test]
    fn argument_table_state_is_binding_only_and_resolved_at_dispatch() {
        let mut fixture = Fixture::new();
        for resource in [100, 101] {
            fixture.resources.insert(id(resource), buffer_kind());
        }
        fixture
            .resources
            .insert(id(200), texture_kind(md::TEXTURE_USAGE_SHADER_READ));
        fixture.functions.insert(
            id(10),
            Some(ShaderAccess {
                writable_buffers: BTreeSet::from([1]),
                writable_textures: BTreeSet::new(),
            }),
        );
        fixture
            .compute_pipelines
            .insert(id(20), compute_pipeline(10));
        let table = md::ArgumentTableState {
            buffers: vec![
                (0, md::ArgumentBufferBinding::Resource { resource: id(100) }),
                (1, md::ArgumentBufferBinding::Resource { resource: id(101) }),
            ],
            textures: vec![(0, Some(id(200)))],
            samplers: Vec::new(),
        };
        let bindings = vec![
            md::Command::SetComputePipelineState(Some(id(20))),
            md::Command::SetArgumentTableState {
                table: id(30),
                state: table,
            },
            md::Command::SetComputeArgumentTable(Some(id(30))),
        ];
        assert!(fixture.writes(&bindings).is_empty());
        let mut commands = bindings;
        commands.push(md::Command::DispatchThreadgroups {
            groups: [1, 1, 1],
            threads_per_threadgroup: [1, 1, 1],
        });
        assert_eq!(fixture.writes(&commands), BTreeSet::from([id(101)]));
    }

    #[test]
    fn render_pass_attachments_are_written_but_binding_commands_are_not() {
        let mut fixture = Fixture::new();
        fixture
            .resources
            .insert(id(300), texture_kind(md::TEXTURE_USAGE_RENDER_TARGET));
        fixture
            .resources
            .insert(id(500), texture_kind(md::TEXTURE_USAGE_SHADER_READ));
        let attachment = md::RenderPassAttachment {
            texture: id(300),
            level: 0,
            slice: 0,
            depth_plane: 0,
            load_action: 0,
            store_action: 0,
            clear_color: [0.0; 4],
            clear_depth: 0.0,
            clear_stencil: 0,
            resolve_texture: None,
            resolve_level: 0,
            resolve_slice: 0,
            resolve_depth_plane: 0,
        };
        let pass = md::RenderPassDesc {
            color_attachments: vec![Some(attachment)],
            depth_attachment: None,
            stencil_attachment: None,
            visibility_result_buffer: None,
            render_target_width: 16,
            render_target_height: 16,
            render_target_array_length: 1,
            default_raster_sample_count: 1,
            encoder_options: 0,
            support_color_attachment_mapping: false,
        };
        assert_eq!(
            fixture.writes(&[md::Command::BeginRenderPass(pass)]),
            BTreeSet::from([id(300)])
        );
        assert!(
            fixture
                .writes(&[md::Command::SetFragmentTexture {
                    index: 0,
                    texture: Some(id(500)),
                }])
                .is_empty()
        );
    }

    #[test]
    fn indirect_command_buffer_classifies_selected_slots_only() {
        let mut fixture = Fixture::new();
        for resource in [101, 102] {
            fixture.resources.insert(id(resource), buffer_kind());
        }
        fixture
            .resources
            .insert(id(40), indirect_buffer_kind(true, false, false));
        fixture.functions.insert(
            id(10),
            Some(ShaderAccess {
                writable_buffers: BTreeSet::from([1]),
                writable_textures: BTreeSet::new(),
            }),
        );
        fixture
            .compute_pipelines
            .insert(id(20), compute_pipeline(10));
        fixture.indirect_commands.insert(
            id(40),
            BTreeMap::from([
                (
                    0,
                    vec![
                        md::IndirectCommand::Compute(
                            md::IndirectComputeCommand::SetComputePipelineState(Some(id(20))),
                        ),
                        md::IndirectCommand::Compute(md::IndirectComputeCommand::SetKernelBuffer {
                            index: 1,
                            resource: Some(id(101)),
                            offset: 0,
                        }),
                        md::IndirectCommand::Compute(
                            md::IndirectComputeCommand::DispatchThreadgroups {
                                groups: [1, 1, 1],
                                threads_per_threadgroup: [1, 1, 1],
                            },
                        ),
                    ],
                ),
                (
                    1,
                    vec![
                        md::IndirectCommand::Compute(
                            md::IndirectComputeCommand::SetComputePipelineState(Some(id(20))),
                        ),
                        md::IndirectCommand::Compute(md::IndirectComputeCommand::SetKernelBuffer {
                            index: 1,
                            resource: Some(id(102)),
                            offset: 0,
                        }),
                        md::IndirectCommand::Compute(
                            md::IndirectComputeCommand::DispatchThreadgroups {
                                groups: [1, 1, 1],
                                threads_per_threadgroup: [1, 1, 1],
                            },
                        ),
                    ],
                ),
            ]),
        );
        let first = fixture.writes(&[md::Command::ExecuteIndirect {
            buffer: id(40),
            range: md::IndirectRange::Range {
                location: 0,
                length: 1,
            },
        }]);
        assert_eq!(first, BTreeSet::from([id(101)]));
        let second = fixture.writes(&[md::Command::ExecuteIndirect {
            buffer: id(40),
            range: md::IndirectRange::Range {
                location: 1,
                length: 1,
            },
        }]);
        assert_eq!(second, BTreeSet::from([id(102)]));
    }

    #[test]
    fn indirect_range_buffer_selects_sparse_slots_and_missing_content_stays_conservative() {
        let mut fixture = Fixture::new();
        for resource in [101, 102, 103] {
            fixture.resources.insert(id(resource), buffer_kind());
        }
        fixture
            .resources
            .insert(id(40), indirect_buffer_kind(true, false, false));
        fixture.resources.insert(id(50), buffer_kind());
        fixture
            .functions
            .insert(id(10), Some(writable_buffers([1])));
        fixture
            .compute_pipelines
            .insert(id(20), compute_pipeline(10));
        fixture.indirect_commands.insert(
            id(40),
            BTreeMap::from([
                (0, indirect_slot_commands(20, 101)),
                (2, indirect_slot_commands(20, 102)),
                (5, indirect_slot_commands(20, 103)),
            ]),
        );
        fixture.contents.insert(
            id(50),
            [2u32.to_le_bytes(), 1u32.to_le_bytes()]
                .into_iter()
                .flatten()
                .collect(),
        );
        let command = md::Command::ExecuteIndirect {
            buffer: id(40),
            range: md::IndirectRange::Buffer {
                buffer: id(50),
                offset: 0,
            },
        };
        assert_eq!(
            fixture.writes(std::slice::from_ref(&command)),
            BTreeSet::from([id(102)])
        );
        fixture.contents.clear();
        assert_eq!(
            fixture.writes(&[command]),
            BTreeSet::from([id(101), id(102), id(103)])
        );
    }

    #[test]
    fn machine_learning_dispatch_respects_binding_access_and_encoding_state() {
        let mut fixture = Fixture::new();
        for resource in [100, 101, 102, 103] {
            fixture.resources.insert(id(resource), buffer_kind());
        }
        fixture.resources.insert(id(60), buffer_kind());
        fixture.machine_learning_pipelines.insert(
            id(20),
            md::MachineLearningPipelineDesc {
                function: id(10),
                input_dimensions: Vec::new(),
                bindings: [(0, 0), (1, 2), (2, 1)]
                    .into_iter()
                    .map(|(index, access)| md::MachineLearningBinding {
                        name: format!("binding{index}"),
                        index,
                        binding_type: md::BINDING_TYPE_TENSOR,
                        access,
                        tensor_data_type: None,
                        dimensions: None,
                    })
                    .collect(),
                intermediates_heap_size: 0,
            },
        );
        let table = md::ArgumentTableState {
            buffers: [100, 101, 102, 103]
                .into_iter()
                .enumerate()
                .map(|(index, resource)| {
                    (
                        index as u32,
                        md::ArgumentBufferBinding::Resource {
                            resource: id(resource),
                        },
                    )
                })
                .collect(),
            textures: Vec::new(),
            samplers: Vec::new(),
        };
        let commands = vec![
            md::Command::BeginMachineLearning,
            md::Command::SetMachineLearningPipelineState(Some(id(20))),
            md::Command::SetArgumentTableState {
                table: id(30),
                state: table,
            },
            md::Command::SetMachineLearningArgumentTable(Some(id(30))),
            md::Command::DispatchNetwork {
                intermediates_heap: id(60),
            },
        ];
        assert_eq!(
            fixture.writes(&commands),
            BTreeSet::from([id(60), id(101), id(102), id(103)])
        );
        assert_eq!(
            fixture.writes(&[md::Command::DispatchNetwork {
                intermediates_heap: id(60),
            }]),
            BTreeSet::from([id(60)])
        );
        assert_eq!(fixture.writes(&[md::Command::EndEncoding]), BTreeSet::new());
    }

    #[test]
    fn end_encoding_clears_encoder_pipeline_and_bindings() {
        let mut fixture = Fixture::new();
        fixture.resources.insert(id(100), buffer_kind());
        fixture
            .functions
            .insert(id(10), Some(writable_buffers([1])));
        fixture
            .compute_pipelines
            .insert(id(20), compute_pipeline(10));
        let commands = vec![
            md::Command::BeginCompute,
            md::Command::SetComputePipelineState(Some(id(20))),
            md::Command::SetComputeBuffer {
                index: 1,
                resource: Some(id(100)),
                offset: 0,
            },
            md::Command::EndEncoding,
            md::Command::DispatchThreadgroups {
                groups: [1, 1, 1],
                threads_per_threadgroup: [1, 1, 1],
            },
        ];
        assert!(fixture.writes(&commands).is_empty());
        let commands = vec![
            md::Command::BeginCompute,
            md::Command::SetComputePipelineState(Some(id(20))),
            md::Command::SetComputeBuffer {
                index: 1,
                resource: Some(id(100)),
                offset: 0,
            },
            md::Command::DispatchThreadgroups {
                groups: [1, 1, 1],
                threads_per_threadgroup: [1, 1, 1],
            },
        ];
        assert_eq!(fixture.writes(&commands), BTreeSet::from([id(100)]));
    }

    fn writable_buffers<const N: usize>(indices: [u32; N]) -> ShaderAccess {
        ShaderAccess {
            writable_buffers: indices.into_iter().collect(),
            writable_textures: BTreeSet::new(),
        }
    }

    fn indirect_slot_commands(pipeline: u32, resource: u32) -> Vec<md::IndirectCommand> {
        vec![
            md::IndirectCommand::Compute(md::IndirectComputeCommand::SetComputePipelineState(
                Some(id(pipeline)),
            )),
            md::IndirectCommand::Compute(md::IndirectComputeCommand::SetKernelBuffer {
                index: 1,
                resource: Some(id(resource)),
                offset: 0,
            }),
            md::IndirectCommand::Compute(md::IndirectComputeCommand::DispatchThreadgroups {
                groups: [1, 1, 1],
                threads_per_threadgroup: [1, 1, 1],
            }),
        ]
    }
}
