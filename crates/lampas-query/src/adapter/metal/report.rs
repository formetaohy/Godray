use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Access, AttachmentReport, BlendStateReport, BlendTargetReport, DepthStencilStateReport,
    DrawParameters, Event, EventKind, Frame as QueryFrame, HistoryRequest, IndexStream,
    PipelineInfo, PixelInfo, QueryError, RasterizerStateReport, ResourceAccess, ResourceInfo,
    ScissorStateReport, StencilFaceReport, SubmissionInfo, TimingCounter, TimingInfo, TimingSpan,
    VertexStream, ViewportStateReport,
};
use lampas_core::ObjectId;
use lampas_image::{ImageAspect, PixelFormat};
use lampas_metal::file::{Capture, Error as FileError};
use lampas_metal::layout;
use lampas_model::ContentStage;
use lampas_model::metal as md;
use lampas_model::profile::{GpuProfile, ProfileCommand, ProfileKind, ProfileSample, ProfileSpan};

use crate::adapter::Error;
use crate::adapter::selection::Selection;
use crate::geometry::{GeometryIssue, analysis_issues, empty_draw, mesh_issues};
use crate::texel::{TexelData, TexelRegion, TexelSample};
use crate::view::{AttachmentView, EventsView, FrameView, FramesView, PassView, PassesView};

fn metal_error(message: impl Into<String>) -> Error {
    Error::Metal(FileError::Metal(message.into()))
}

fn function_label(capture: &Capture, id: ObjectId) -> String {
    capture.functions.get(&id).map_or_else(
        || id.raw().to_string(),
        |function| format!("{}:{}", id.raw(), function.name),
    )
}

fn function_reference(_capture: &Capture, id: ObjectId) -> String {
    crate::adapter::format::reference(id)
}

fn pixel_info(texture: &md::TextureDesc) -> (Option<PixelInfo>, Option<String>) {
    let format = layout::pixel_format(texture.pixel_format);
    let info = format.map(|format| {
        let extent = if texture.texture_type == layout::TEXTURE_TYPE_3D {
            [
                texture.width.max(1),
                texture.height.max(1),
                texture.depth.max(1),
            ]
        } else {
            [texture.width.max(1), texture.height.max(1), 1]
        };
        let layers = match texture.texture_type {
            layout::TEXTURE_TYPE_3D | layout::TEXTURE_TYPE_2D_MULTISAMPLE => 1,
            _ => texture.array_length.max(1),
        };
        PixelInfo {
            format,
            format_name: format.name().to_owned(),
            extent,
            mip_levels: texture.mipmap_level_count.max(1),
            layers,
            samples: texture.sample_count.max(1),
        }
    });
    let unreadable = if info.is_none() {
        Some(format!("0x{:x}", texture.pixel_format))
    } else {
        None
    };
    (info, unreadable)
}

pub(crate) struct MetalFrameState {
    argument_states: BTreeMap<ObjectId, md::ArgumentTableState>,
    render_arguments: [Option<ObjectId>; 5],
    compute_argument: Option<ObjectId>,
    machine_learning_argument: Option<ObjectId>,
    pipeline: MetalFramePipelines,
    pub(crate) buffers: [BTreeMap<u32, ObjectId>; 6],
    pub(crate) textures: [BTreeMap<u32, Option<ObjectId>>; 6],
}

#[derive(Default)]
struct MetalFramePipelines {
    render: Option<ObjectId>,
    compute: Option<ObjectId>,
    machine_learning: Option<ObjectId>,
}

fn overlay_argument_table(
    buffers: &mut BTreeMap<u32, ObjectId>,
    textures: &mut BTreeMap<u32, Option<ObjectId>>,
    state: &md::ArgumentTableState,
) {
    for (index, binding) in &state.buffers {
        match binding {
            md::ArgumentBufferBinding::Cleared => {
                buffers.remove(index);
            }
            md::ArgumentBufferBinding::Resource { resource } => {
                buffers.insert(*index, *resource);
            }
            md::ArgumentBufferBinding::Address {
                buffer: resource, ..
            } => {
                buffers.insert(*index, *resource);
            }
        }
    }
    for (index, texture) in &state.textures {
        match texture {
            Some(texture) => {
                textures.insert(*index, Some(*texture));
            }
            None => {
                textures.remove(index);
            }
        }
    }
}

impl MetalFrameState {
    fn new() -> Self {
        Self {
            argument_states: BTreeMap::new(),
            render_arguments: [None; 5],
            compute_argument: None,
            machine_learning_argument: None,
            pipeline: MetalFramePipelines::default(),
            buffers: std::array::from_fn(|_| BTreeMap::new()),
            textures: std::array::from_fn(|_| BTreeMap::new()),
        }
    }

    fn refresh(&mut self) {
        self.buffers = std::array::from_fn(|_| BTreeMap::new());
        self.textures = std::array::from_fn(|_| BTreeMap::new());
        let render = self.render_arguments;
        for (stage, table) in render.into_iter().enumerate() {
            if let Some(table) = table
                && let Some(state) = self.argument_states.get(&table)
            {
                overlay_argument_table(&mut self.buffers[stage], &mut self.textures[stage], state);
            }
        }
        if let Some(table) = self.compute_argument
            && let Some(state) = self.argument_states.get(&table)
        {
            overlay_argument_table(&mut self.buffers[5], &mut self.textures[5], state);
        }
    }

    fn apply(&mut self, command: &md::Command) {
        match command {
            md::Command::BeginRenderPass(_) => {
                self.pipeline.render = None;
                self.render_arguments = [None; 5];
                self.refresh();
            }
            md::Command::BeginCompute => {
                self.pipeline.compute = None;
                self.compute_argument = None;
                self.render_arguments = [None; 5];
                self.refresh();
            }
            md::Command::BeginBlit | md::Command::BeginAccelerationStructure => {
                self.compute_argument = None;
                self.render_arguments = [None; 5];
                self.refresh();
            }
            md::Command::BeginMachineLearning => {
                self.pipeline.machine_learning = None;
                self.machine_learning_argument = None;
                self.compute_argument = None;
                self.render_arguments = [None; 5];
                self.refresh();
            }
            md::Command::EndEncoding => {
                self.pipeline = MetalFramePipelines::default();
                self.compute_argument = None;
                self.machine_learning_argument = None;
                self.render_arguments = [None; 5];
                self.refresh();
            }
            md::Command::SetRenderPipelineState(pipeline) => self.pipeline.render = *pipeline,
            md::Command::SetComputePipelineState(pipeline) => self.pipeline.compute = *pipeline,
            md::Command::SetMachineLearningPipelineState(pipeline) => {
                self.pipeline.machine_learning = *pipeline;
            }
            md::Command::SetMachineLearningArgumentTable(table) => {
                self.machine_learning_argument = *table;
            }
            md::Command::SetRenderArgumentTable { stages, table } => {
                for (bit, slot) in self.render_arguments.iter_mut().enumerate() {
                    if stages & (1 << bit) != 0 {
                        *slot = Some(*table);
                    }
                }
                self.refresh();
            }
            md::Command::SetComputeArgumentTable(table) => {
                self.compute_argument = *table;
                self.refresh();
            }
            md::Command::SetArgumentTableState { table, state } => {
                self.argument_states.insert(*table, state.clone());
                self.refresh();
            }
            md::Command::SetVertexBuffer {
                index, resource, ..
            } => set_buffer_slot(&mut self.buffers[0], *index, *resource),
            md::Command::SetFragmentBuffer {
                index, resource, ..
            } => set_buffer_slot(&mut self.buffers[1], *index, *resource),
            md::Command::SetTileBuffer {
                index, resource, ..
            } => set_buffer_slot(&mut self.buffers[2], *index, *resource),
            md::Command::SetObjectBuffer {
                index, resource, ..
            } => set_buffer_slot(&mut self.buffers[3], *index, *resource),
            md::Command::SetMeshBuffer {
                index, resource, ..
            } => set_buffer_slot(&mut self.buffers[4], *index, *resource),
            md::Command::SetComputeBuffer {
                index, resource, ..
            } => set_buffer_slot(&mut self.buffers[5], *index, *resource),
            md::Command::SetVertexTexture { index, texture } => {
                set_texture_slot(&mut self.textures[0], *index, *texture);
            }
            md::Command::SetFragmentTexture { index, texture } => {
                set_texture_slot(&mut self.textures[1], *index, *texture);
            }
            md::Command::SetTileTexture { index, texture } => {
                set_texture_slot(&mut self.textures[2], *index, *texture);
            }
            md::Command::SetObjectTexture { index, texture } => {
                set_texture_slot(&mut self.textures[3], *index, *texture);
            }
            md::Command::SetMeshTexture { index, texture } => {
                set_texture_slot(&mut self.textures[4], *index, *texture);
            }
            md::Command::SetComputeTexture { index, texture } => {
                set_texture_slot(&mut self.textures[5], *index, *texture);
            }
            _ => {}
        }
    }
}

fn set_buffer_slot(slots: &mut BTreeMap<u32, ObjectId>, index: u32, resource: Option<ObjectId>) {
    match resource {
        Some(resource) => {
            slots.insert(index, resource);
        }
        None => {
            slots.remove(&index);
        }
    }
}

fn set_texture_slot(
    slots: &mut BTreeMap<u32, Option<ObjectId>>,
    index: u32,
    texture: Option<ObjectId>,
) {
    match texture {
        Some(texture) => {
            slots.insert(index, Some(texture));
        }
        None => {
            slots.remove(&index);
        }
    }
}

fn metal_function_access(
    capture: &Capture,
    function: ObjectId,
    cache: &mut BTreeMap<ObjectId, Option<lampas_shader::access::AccessSet>>,
) -> Option<lampas_shader::access::AccessSet> {
    cache
        .entry(function)
        .or_insert_with(|| {
            let function = capture.functions.get(&function)?;
            let library = capture.libraries.get(&function.library)?;
            lampas_metal::access::function_access(library, function)
        })
        .clone()
}

fn render_stage_functions(
    capture: &Capture,
    pipeline: ObjectId,
    command: &md::Command,
) -> Vec<(usize, ObjectId)> {
    let Some(desc) = capture.render_pipelines.get(&pipeline) else {
        return Vec::new();
    };
    match desc {
        md::RenderPipelineDesc::Vertex(desc) => {
            if matches!(command, md::Command::DispatchThreadsPerTile { .. }) {
                return Vec::new();
            }
            let mut stages = vec![(0, desc.vertex_function)];
            if let Some(fragment) = desc.fragment_function {
                stages.push((1, fragment));
            }
            stages
        }
        md::RenderPipelineDesc::Mesh(desc) => {
            if matches!(command, md::Command::DispatchThreadsPerTile { .. }) {
                return Vec::new();
            }
            let mut stages = Vec::new();
            if let Some(object) = desc.object_function {
                stages.push((3, object));
            }
            if let Some(mesh) = desc.mesh_function {
                stages.push((4, mesh));
            }
            if let Some(fragment) = desc.fragment_function {
                stages.push((1, fragment));
            }
            stages
        }
        md::RenderPipelineDesc::Tile(desc) => {
            if matches!(command, md::Command::DispatchThreadsPerTile { .. }) {
                vec![(2, desc.tile_function)]
            } else {
                Vec::new()
            }
        }
    }
}

fn active_shader_stages(
    capture: &Capture,
    state: &MetalFrameState,
    command: &md::Command,
) -> Vec<(usize, ObjectId)> {
    match command {
        md::Command::DispatchThreadgroups { .. }
        | md::Command::DispatchThreads { .. }
        | md::Command::DispatchThreadgroupsIndirect { .. }
        | md::Command::DispatchThreadsIndirect { .. } => state
            .pipeline
            .compute
            .and_then(|pipeline| capture.compute_pipelines.get(&pipeline))
            .map(|desc| vec![(5, desc.function)])
            .unwrap_or_default(),
        md::Command::DispatchThreadsPerTile { .. } => {
            if state.pipeline.render.is_some() {
                state
                    .pipeline
                    .render
                    .map(|pipeline| render_stage_functions(capture, pipeline, command))
                    .unwrap_or_default()
            } else {
                state
                    .pipeline
                    .compute
                    .and_then(|pipeline| capture.compute_pipelines.get(&pipeline))
                    .map(|desc| vec![(5, desc.function)])
                    .unwrap_or_default()
            }
        }
        md::Command::DrawPrimitives(_)
        | md::Command::DrawIndexedPrimitives(_)
        | md::Command::DrawPatches(_)
        | md::Command::DrawIndexedPatches(_)
        | md::Command::DrawPrimitivesIndirect { .. }
        | md::Command::DrawIndexedPrimitivesIndirect { .. }
        | md::Command::DrawMeshThreadgroups { .. }
        | md::Command::DrawMeshThreads { .. }
        | md::Command::DrawMeshThreadgroupsIndirect { .. } => state
            .pipeline
            .render
            .map(|pipeline| render_stage_functions(capture, pipeline, command))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn push_stage_access(
    capture: &Capture,
    state: &MetalFrameState,
    stage: usize,
    function: ObjectId,
    cache: &mut BTreeMap<ObjectId, Option<lampas_shader::access::AccessSet>>,
    out: &mut Vec<ResourceAccess>,
) {
    let push_fallback = |out: &mut Vec<ResourceAccess>| {
        for resource in state.buffers[stage].values() {
            push_access(out, *resource, Access::Read);
        }
        for texture in state.textures[stage].values().flatten() {
            push_access(out, view_resource(capture, *texture), Access::Read);
        }
    };
    let Some(access) =
        metal_function_access(capture, function, cache).filter(|access| access.complete)
    else {
        push_fallback(out);
        return;
    };
    for key in access.reads.union(&access.writes) {
        let Some(role) = access.access(key.class, 0, key.binding) else {
            continue;
        };
        let access = match (role.read, role.write) {
            (true, true) => Access::ReadWrite,
            (true, false) => Access::Read,
            (false, true) => Access::Write,
            (false, false) => continue,
        };
        match key.class {
            lampas_shader::access::BindingClass::Buffer => {
                if let Some(resource) = state.buffers[stage].get(&key.binding) {
                    push_access(out, *resource, access);
                }
            }
            lampas_shader::access::BindingClass::Texture => {
                if let Some(Some(texture)) = state.textures[stage].get(&key.binding) {
                    push_access(out, view_resource(capture, *texture), access);
                }
            }
            _ => {}
        }
    }
}

fn stage_shader_stage(stage: usize) -> lampas_shader::reflect::ShaderStage {
    use lampas_shader::reflect::ShaderStage;
    match stage {
        0 => ShaderStage::Vertex,
        1 => ShaderStage::Fragment,
        2 => ShaderStage::Tile,
        3 => ShaderStage::Object,
        4 => ShaderStage::Mesh,
        _ => ShaderStage::Compute,
    }
}

fn push_shader_access(
    capture: &Capture,
    state: &MetalFrameState,
    command: &md::Command,
    cache: &mut BTreeMap<ObjectId, Option<lampas_shader::access::AccessSet>>,
    skip: &[lampas_shader::reflect::ShaderStage],
    out: &mut Vec<ResourceAccess>,
) {
    for (stage, function) in active_shader_stages(capture, state, command) {
        if skip.contains(&stage_shader_stage(stage)) {
            continue;
        }
        push_stage_access(capture, state, stage, function, cache, out);
    }
}

pub fn query_frame(capture: &Capture, frame: u32) -> QueryFrame {
    query_frame_with_access(capture, frame, &BTreeMap::new())
}

pub fn query_frame_with_access(
    capture: &Capture,
    frame: u32,
    traces: &BTreeMap<u32, lampas_shader::access_trace::DynamicAccess>,
) -> QueryFrame {
    let mut result = QueryFrame {
        frame,
        events: Vec::new(),
        resources: BTreeMap::new(),
        presented: capture.presented_image(frame),
    };
    for resource in capture.resources.values() {
        let (pixel, unreadable_format) = match &resource.resource.kind {
            md::ResourceKind::Buffer(_)
            | md::ResourceKind::Heap(_)
            | md::ResourceKind::Tensor(_) => (None, None),
            md::ResourceKind::Texture(texture) => pixel_info(texture),
            md::ResourceKind::IndirectCommandBuffer(_) => (None, None),
            md::ResourceKind::AccelerationStructure(_) => (None, None),
            md::ResourceKind::VisibleFunctionTable(_) => (None, None),
            md::ResourceKind::IntersectionFunctionTable(_) => (None, None),
            md::ResourceKind::Fence | md::ResourceKind::Event(_) => (None, None),
        };
        result.resources.insert(
            resource.id,
            ResourceInfo {
                id: resource.id,
                kind: match &resource.resource.kind {
                    md::ResourceKind::Buffer(_) => "buffer".to_owned(),
                    md::ResourceKind::Texture(texture) => {
                        texture_kind_name(texture.texture_type).to_owned()
                    }
                    md::ResourceKind::IndirectCommandBuffer(_) => {
                        "indirect-command-buffer".to_owned()
                    }
                    md::ResourceKind::AccelerationStructure(_) => {
                        "acceleration-structure".to_owned()
                    }
                    md::ResourceKind::VisibleFunctionTable(_) => {
                        "visible-function-table".to_owned()
                    }
                    md::ResourceKind::IntersectionFunctionTable(_) => {
                        "intersection-function-table".to_owned()
                    }
                    md::ResourceKind::Tensor(_) => "tensor".to_owned(),
                    md::ResourceKind::Heap(_) => "heap".to_owned(),
                    md::ResourceKind::Fence => "fence".to_owned(),
                    md::ResourceKind::Event(_) => "event".to_owned(),
                },
                name: resource.resource.name.clone(),
                pixel,
                unreadable_format,
            },
        );
    }
    let Some(entry) = capture.frames.get(&frame) else {
        return result;
    };
    let mut state = MetalFrameState::new();
    let mut access_cache = BTreeMap::new();
    for (index, command) in entry.commands.iter().enumerate() {
        state.apply(command);
        let event_id = index as u32 + 1;
        let mapped = traces
            .get(&event_id)
            .map(|dynamic| super::access::map_event_access(capture, &state, dynamic));
        let skip = mapped
            .as_ref()
            .map(|mapped| mapped.stages.as_slice())
            .unwrap_or(&[]);
        let mut accesses = command_accesses(capture, frame, command);
        if command_consumes_arguments(command) {
            for resource in argument_table_indirect_command_buffers(
                capture,
                &state.argument_states,
                state
                    .render_arguments
                    .iter()
                    .copied()
                    .chain(std::iter::once(state.compute_argument)),
            ) {
                push_access(&mut accesses, resource, Access::ReadWrite);
            }
        }
        if matches!(command, md::Command::DispatchNetwork { .. })
            && let (Some(pipeline), Some(table)) = (
                state.pipeline.machine_learning,
                state.machine_learning_argument,
            )
            && let Some(table_state) = state.argument_states.get(&table)
        {
            let bindings = capture
                .machine_learning_pipelines
                .get(&pipeline)
                .map(|pipeline| pipeline.bindings.as_slice())
                .unwrap_or_default();
            for (slot, binding) in &table_state.buffers {
                match binding {
                    md::ArgumentBufferBinding::Cleared => {}
                    md::ArgumentBufferBinding::Resource { resource } => {
                        let tensor_binding = bindings.iter().find(|candidate| {
                            candidate.binding_type == md::BINDING_TYPE_TENSOR
                                && candidate.index == *slot
                        });
                        let access = match tensor_binding {
                            Some(binding) => match binding.access {
                                0 => Access::Read,
                                2 => Access::Write,
                                _ => Access::ReadWrite,
                            },
                            None => {
                                if matches!(
                                    capture
                                        .resources
                                        .get(resource)
                                        .map(|entry| &entry.resource.kind),
                                    Some(md::ResourceKind::Tensor(_))
                                ) {
                                    Access::ReadWrite
                                } else {
                                    Access::Read
                                }
                            }
                        };
                        push_access(&mut accesses, *resource, access);
                    }
                    md::ArgumentBufferBinding::Address { buffer, .. } => {
                        push_access(&mut accesses, *buffer, Access::Read);
                    }
                }
            }
            for (_, texture) in &table_state.textures {
                if let Some(texture) = texture {
                    push_access(
                        &mut accesses,
                        view_resource(capture, *texture),
                        Access::Read,
                    );
                }
            }
        }
        let mut dynamic = Vec::new();
        if !matches!(command, md::Command::DispatchNetwork { .. }) {
            push_shader_access(
                capture,
                &state,
                command,
                &mut access_cache,
                skip,
                &mut accesses,
            );
        }
        if let Some(mapped) = mapped {
            for detail in mapped.resources.into_values() {
                push_access(&mut accesses, detail.resource, detail.access);
                dynamic.push(detail);
            }
        }
        let pipeline = match command {
            md::Command::DrawPrimitives(_)
            | md::Command::DrawIndexedPrimitives(_)
            | md::Command::DrawPatches(_)
            | md::Command::DrawIndexedPatches(_)
            | md::Command::DrawPrimitivesIndirect { .. }
            | md::Command::DrawIndexedPrimitivesIndirect { .. }
            | md::Command::DrawMeshThreadgroups { .. }
            | md::Command::DrawMeshThreads { .. }
            | md::Command::DrawMeshThreadgroupsIndirect { .. } => state.pipeline.render,
            md::Command::DispatchThreadgroups { .. }
            | md::Command::DispatchThreads { .. }
            | md::Command::DispatchThreadgroupsIndirect { .. }
            | md::Command::DispatchThreadsIndirect { .. } => state.pipeline.compute,
            md::Command::DispatchThreadsPerTile { .. } => {
                state.pipeline.render.or(state.pipeline.compute)
            }
            md::Command::DispatchNetwork { .. } => state.pipeline.machine_learning,
            _ => state
                .pipeline
                .render
                .or(state.pipeline.compute)
                .or(state.pipeline.machine_learning),
        };
        let mut event = Event::new(
            event_id,
            event_kind(command),
            crate::adapter::metal::command_description(command),
        )
        .with_accesses(accesses)
        .with_pipeline(pipeline);
        event.dynamic = dynamic;
        if let Some(draw) = direct_draw_parameters(command) {
            event.draw = Some(draw);
        }
        result.events.push(event);
    }
    result
}

fn texture_kind_name(texture_type: u32) -> &'static str {
    match texture_type {
        layout::TEXTURE_TYPE_1D => "texture1d",
        layout::TEXTURE_TYPE_1D_ARRAY => "texture1d-array",
        layout::TEXTURE_TYPE_2D => "texture2d",
        layout::TEXTURE_TYPE_2D_ARRAY => "texture2d-array",
        layout::TEXTURE_TYPE_2D_MULTISAMPLE => "texture2d-multisample",
        layout::TEXTURE_TYPE_CUBE => "texturecube",
        layout::TEXTURE_TYPE_CUBE_ARRAY => "texturecube-array",
        layout::TEXTURE_TYPE_3D => "texture3d",
        layout::TEXTURE_TYPE_2D_MULTISAMPLE_ARRAY => "texture2d-multisample-array",
        _ => "texture",
    }
}

fn direct_draw_parameters(command: &md::Command) -> Option<DrawParameters> {
    match command {
        md::Command::DrawPrimitives(draw) => Some(DrawParameters::direct(
            draw.vertex_count,
            0,
            draw.instance_count,
            draw.vertex_start,
            0,
            0,
            draw.base_instance,
        )),
        md::Command::DrawIndexedPrimitives(draw) => Some(DrawParameters::direct(
            0,
            draw.index_count,
            draw.instance_count,
            0,
            0,
            draw.base_vertex,
            draw.base_instance,
        )),
        md::Command::DrawPatches(draw) => Some(DrawParameters::direct(
            draw.patch_count.saturating_mul(draw.control_points),
            0,
            draw.instance_count,
            draw.patch_start.saturating_mul(draw.control_points),
            0,
            0,
            draw.base_instance,
        )),
        md::Command::DrawIndexedPatches(draw) => Some(DrawParameters::direct(
            0,
            draw.patch_count.saturating_mul(draw.control_points),
            draw.instance_count,
            0,
            draw.patch_start.saturating_mul(draw.control_points),
            0,
            draw.base_instance,
        )),
        _ => None,
    }
}

fn event_kind(command: &md::Command) -> EventKind {
    match command {
        md::Command::DrawPrimitives(_)
        | md::Command::DrawIndexedPrimitives(_)
        | md::Command::DrawPatches(_)
        | md::Command::DrawIndexedPatches(_)
        | md::Command::DrawMeshThreadgroups { .. }
        | md::Command::DrawMeshThreads { .. }
        | md::Command::DrawMeshThreadgroupsIndirect { .. } => EventKind::Draw,
        md::Command::DrawPrimitivesIndirect { .. }
        | md::Command::DrawIndexedPrimitivesIndirect { .. } => EventKind::ExecuteIndirect,
        md::Command::DispatchThreadgroups { .. }
        | md::Command::DispatchThreads { .. }
        | md::Command::DispatchThreadgroupsIndirect { .. }
        | md::Command::DispatchThreadsIndirect { .. }
        | md::Command::DispatchThreadsPerTile { .. }
        | md::Command::DispatchNetwork { .. } => EventKind::Dispatch,
        md::Command::ExecuteIndirect { .. } => EventKind::ExecuteIndirect,
        md::Command::CopyBufferToBuffer { .. }
        | md::Command::CopyTextureToTexture { .. }
        | md::Command::CopyTextureToBuffer { .. }
        | md::Command::CopyBufferToTexture { .. }
        | md::Command::CopyTextureWhole { .. }
        | md::Command::CopyTextureSlices { .. }
        | md::Command::GenerateMipmaps { .. }
        | md::Command::CopyTensor { .. } => EventKind::Copy,
        md::Command::FillBuffer { .. } => EventKind::Clear,
        md::Command::BeginRenderPass(_) => EventKind::RenderPass,
        md::Command::BuildAccelerationStructure { .. }
        | md::Command::RefitAccelerationStructure { .. } => EventKind::BuildAccelerationStructure,
        md::Command::CopyAccelerationStructure { .. }
        | md::Command::CopyAndCompactAccelerationStructure { .. } => {
            EventKind::CopyAccelerationStructure
        }
        md::Command::WriteCompactedAccelerationStructureSize { .. } => {
            EventKind::AccelerationStructureOperation
        }
        md::Command::PushDebugGroup { .. } | md::Command::PopDebugGroup => EventKind::Marker,
        _ => EventKind::Other,
    }
}

pub(crate) fn view_resource(capture: &Capture, id: ObjectId) -> ObjectId {
    capture
        .texture_views
        .get(&id)
        .map_or(id, |view| match &view.source {
            md::TextureViewSource::Texture { texture, .. } => *texture,
            md::TextureViewSource::Buffer { buffer, .. } => *buffer,
        })
}

fn is_indirect_command_buffer(capture: &Capture, resource: ObjectId) -> bool {
    matches!(
        capture
            .resources
            .get(&resource)
            .map(|entry| &entry.resource.kind),
        Some(md::ResourceKind::IndirectCommandBuffer(_))
    )
}

fn argument_table_indirect_command_buffers(
    capture: &Capture,
    argument_states: &BTreeMap<ObjectId, md::ArgumentTableState>,
    tables: impl IntoIterator<Item = Option<ObjectId>>,
) -> Vec<ObjectId> {
    let mut seen = BTreeSet::new();
    let mut resources = Vec::new();
    for table in tables.into_iter().flatten() {
        let Some(state) = argument_states.get(&table) else {
            continue;
        };
        for (_, binding) in &state.buffers {
            let md::ArgumentBufferBinding::Resource { resource } = binding else {
                continue;
            };
            if is_indirect_command_buffer(capture, *resource) && seen.insert(*resource) {
                resources.push(*resource);
            }
        }
    }
    resources
}

const RENDER_ARGUMENT_STAGES: [&str; 5] = ["vertex", "fragment", "tile", "object", "mesh"];

fn command_consumes_arguments(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawPrimitives(_)
            | md::Command::DrawIndexedPrimitives(_)
            | md::Command::DrawPatches(_)
            | md::Command::DrawIndexedPatches(_)
            | md::Command::DrawPrimitivesIndirect { .. }
            | md::Command::DrawIndexedPrimitivesIndirect { .. }
            | md::Command::DrawMeshThreadgroups { .. }
            | md::Command::DrawMeshThreads { .. }
            | md::Command::DrawMeshThreadgroupsIndirect { .. }
            | md::Command::DispatchThreadgroups { .. }
            | md::Command::DispatchThreads { .. }
            | md::Command::DispatchThreadgroupsIndirect { .. }
            | md::Command::DispatchThreadsIndirect { .. }
            | md::Command::DispatchThreadsPerTile { .. }
            | md::Command::ExecuteIndirect { .. }
    )
}

fn push_access(out: &mut Vec<ResourceAccess>, resource: ObjectId, access: Access) {
    if resource.is_none() {
        return;
    }
    if let Some(existing) = out
        .iter_mut()
        .find(|candidate| candidate.resource == resource)
    {
        existing.access = combine_access(existing.access, access);
    } else {
        out.push(ResourceAccess { resource, access });
    }
}

fn combine_access(left: Access, right: Access) -> Access {
    let read = matches!(left, Access::Read | Access::ReadWrite)
        || matches!(right, Access::Read | Access::ReadWrite);
    let write = matches!(left, Access::Write | Access::ReadWrite)
        || matches!(right, Access::Write | Access::ReadWrite);
    match (read, write) {
        (true, true) => Access::ReadWrite,
        (true, false) => Access::Read,
        (false, true) => Access::Write,
        (false, false) => Access::State,
    }
}

fn indirect_command_accesses(
    capture: &Capture,
    frame: u32,
    buffer: ObjectId,
    slot_range: Option<(usize, usize)>,
    out: &mut Vec<ResourceAccess>,
) {
    let Some(slots) = capture
        .frames
        .get(&frame)
        .and_then(|entry| entry.indirect_commands.get(&buffer))
    else {
        return;
    };
    let (start, end) = slot_range.unwrap_or((0, slots.len()));
    for slot in slots.iter().skip(start).take(end.saturating_sub(start)) {
        for command in slot {
            match command {
                md::IndirectCommand::Render(command) => match command {
                    md::IndirectRenderCommand::SetVertexBuffer {
                        resource: Some(resource),
                        ..
                    }
                    | md::IndirectRenderCommand::SetVertexBufferStride {
                        resource: Some(resource),
                        ..
                    }
                    | md::IndirectRenderCommand::SetFragmentBuffer {
                        resource: Some(resource),
                        ..
                    }
                    | md::IndirectRenderCommand::SetObjectBuffer {
                        resource: Some(resource),
                        ..
                    }
                    | md::IndirectRenderCommand::SetMeshBuffer {
                        resource: Some(resource),
                        ..
                    } => push_access(out, *resource, Access::Read),
                    md::IndirectRenderCommand::DrawIndexedPrimitives(draw) => {
                        if let Some(buffer) = draw.index_buffer {
                            push_access(out, buffer, Access::Read);
                        }
                    }
                    md::IndirectRenderCommand::DrawPatches(draw) => {
                        if let Some(buffer) = draw.patch_index_buffer {
                            push_access(out, buffer, Access::Read);
                        }
                        push_access(out, draw.tessellation_factor_buffer, Access::Read);
                    }
                    md::IndirectRenderCommand::DrawIndexedPatches(draw) => {
                        if let Some(buffer) = draw.patch_index_buffer {
                            push_access(out, buffer, Access::Read);
                        }
                        push_access(out, draw.control_point_index_buffer, Access::Read);
                        push_access(out, draw.tessellation_factor_buffer, Access::Read);
                    }
                    _ => {}
                },
                md::IndirectCommand::Compute(command) => {
                    if let md::IndirectComputeCommand::SetKernelBuffer {
                        resource: Some(resource),
                        ..
                    }
                    | md::IndirectComputeCommand::SetKernelBufferStride {
                        resource: Some(resource),
                        ..
                    } = command
                    {
                        push_access(out, *resource, Access::Read);
                    }
                }
            }
        }
    }
}

fn acceleration_descriptor_accesses(
    descriptor: &md::AccelerationStructureDescriptor,
    out: &mut Vec<ResourceAccess>,
) {
    match descriptor {
        md::AccelerationStructureDescriptor::Primitive(primitive) => {
            for geometry in &primitive.geometries {
                if let Some(slice) = geometry.primitive_data_buffer {
                    push_access(out, slice.buffer, Access::Read);
                }
                match &geometry.geometry {
                    md::GeometryKind::Triangles(triangles) => {
                        for slice in &triangles.vertex_buffers {
                            push_access(out, slice.buffer, Access::Read);
                        }
                        for slice in [triangles.index_buffer, triangles.transformation_matrix]
                            .into_iter()
                            .flatten()
                        {
                            push_access(out, slice.buffer, Access::Read);
                        }
                    }
                    md::GeometryKind::BoundingBoxes(boxes) => {
                        for slice in &boxes.bounding_box_buffers {
                            push_access(out, slice.buffer, Access::Read);
                        }
                    }
                }
            }
        }
        md::AccelerationStructureDescriptor::Instance(instance) => {
            if let Some(slice) = instance.instance_descriptor_buffer {
                push_access(out, slice.buffer, Access::Read);
            }
            if let md::InstanceCount::Indirect {
                buffer: Some(slice),
                ..
            } = &instance.count
            {
                push_access(out, slice.buffer, Access::Read);
            }
            if let Some(motion) = &instance.motion_transforms {
                if let Some(slice) = motion.buffer {
                    push_access(out, slice.buffer, Access::Read);
                }
                if let Some(slice) = motion.count_buffer {
                    push_access(out, slice.buffer, Access::Read);
                }
            }
            for structure in &instance.instanced_acceleration_structures {
                push_access(out, *structure, Access::Read);
            }
            for structure in instance.resource_structures.values() {
                push_access(out, *structure, Access::Read);
            }
        }
    }
}

fn command_accesses(capture: &Capture, frame: u32, command: &md::Command) -> Vec<ResourceAccess> {
    let mut out = Vec::new();
    match command {
        md::Command::BeginRenderPass(desc) => {
            for attachment in desc.color_attachments.iter().flatten() {
                push_access(&mut out, attachment.texture, Access::Write);
                if let Some(resolve) = attachment.resolve_texture {
                    push_access(&mut out, resolve, Access::Write);
                }
            }
            if let Some(attachment) = &desc.depth_attachment {
                push_access(&mut out, attachment.texture, Access::Write);
                if let Some(resolve) = attachment.resolve_texture {
                    push_access(&mut out, resolve, Access::Write);
                }
            }
            if let Some(attachment) = &desc.stencil_attachment {
                push_access(&mut out, attachment.texture, Access::Write);
                if let Some(resolve) = attachment.resolve_texture {
                    push_access(&mut out, resolve, Access::Write);
                }
            }
            if let Some(buffer) = desc.visibility_result_buffer {
                push_access(&mut out, buffer, Access::Write);
            }
        }
        md::Command::SetVertexBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetFragmentBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetObjectBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetMeshBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetTileBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetComputeBuffer {
            resource: Some(resource),
            ..
        } => push_access(&mut out, *resource, Access::State),
        md::Command::SetVertexTexture {
            texture: Some(texture),
            ..
        }
        | md::Command::SetFragmentTexture {
            texture: Some(texture),
            ..
        }
        | md::Command::SetObjectTexture {
            texture: Some(texture),
            ..
        }
        | md::Command::SetMeshTexture {
            texture: Some(texture),
            ..
        }
        | md::Command::SetTileTexture {
            texture: Some(texture),
            ..
        }
        | md::Command::SetComputeTexture {
            texture: Some(texture),
            ..
        } => push_access(&mut out, *texture, Access::State),
        md::Command::DrawIndexedPrimitives(draw) => {
            if let Some(buffer) = draw.index_buffer {
                push_access(&mut out, buffer, Access::Read);
            }
        }
        md::Command::DrawPatches(draw) => {
            if let Some(buffer) = draw.patch_index_buffer {
                push_access(&mut out, buffer, Access::Read);
            }
            if draw.tessellation_factor_buffer != ObjectId::NONE {
                push_access(&mut out, draw.tessellation_factor_buffer, Access::Read);
            }
        }
        md::Command::DrawIndexedPatches(draw) => {
            if let Some(buffer) = draw.patch_index_buffer {
                push_access(&mut out, buffer, Access::Read);
            }
            push_access(&mut out, draw.control_point_index_buffer, Access::Read);
            if draw.tessellation_factor_buffer != ObjectId::NONE {
                push_access(&mut out, draw.tessellation_factor_buffer, Access::Read);
            }
        }
        md::Command::CopyBufferToBuffer {
            source,
            destination,
            ..
        } => {
            push_access(&mut out, *source, Access::Read);
            push_access(&mut out, *destination, Access::Write);
        }
        md::Command::CopyTextureToTexture {
            source,
            destination,
            ..
        }
        | md::Command::CopyTextureToBuffer {
            source,
            destination,
            ..
        }
        | md::Command::CopyBufferToTexture {
            source,
            destination,
            ..
        }
        | md::Command::CopyTextureWhole {
            source,
            destination,
        }
        | md::Command::CopyTextureSlices {
            source,
            destination,
            ..
        } => {
            push_access(&mut out, *source, Access::Read);
            push_access(&mut out, *destination, Access::Write);
        }
        md::Command::GenerateMipmaps { texture } => {
            push_access(&mut out, *texture, Access::ReadWrite);
        }
        md::Command::CopyTensor {
            source,
            destination,
            ..
        } => {
            push_access(&mut out, *source, Access::Read);
            push_access(&mut out, *destination, Access::Write);
        }
        md::Command::DispatchNetwork { intermediates_heap } => {
            push_access(&mut out, *intermediates_heap, Access::Read);
        }
        md::Command::FillBuffer { buffer, .. } => push_access(&mut out, *buffer, Access::Write),
        md::Command::DrawPrimitivesIndirect {
            indirect_buffer, ..
        } => push_access(&mut out, *indirect_buffer, Access::Read),
        md::Command::DrawIndexedPrimitivesIndirect {
            index_buffer,
            indirect_buffer,
            ..
        } => {
            if let Some(buffer) = index_buffer {
                push_access(&mut out, *buffer, Access::Read);
            }
            push_access(&mut out, *indirect_buffer, Access::Read);
        }
        md::Command::DispatchThreadgroupsIndirect {
            indirect_buffer, ..
        }
        | md::Command::DrawMeshThreadgroupsIndirect {
            indirect_buffer, ..
        }
        | md::Command::DispatchThreadsIndirect {
            indirect_buffer, ..
        } => push_access(&mut out, *indirect_buffer, Access::Read),
        md::Command::SetArgumentTableState { state, .. } => {
            for (_, binding) in &state.buffers {
                match binding {
                    md::ArgumentBufferBinding::Cleared => {}
                    md::ArgumentBufferBinding::Resource { resource }
                    | md::ArgumentBufferBinding::Address {
                        buffer: resource, ..
                    } => {
                        push_access(&mut out, *resource, Access::State);
                    }
                }
            }
            for (_, texture) in &state.textures {
                if let Some(texture) = texture {
                    push_access(&mut out, view_resource(capture, *texture), Access::State);
                }
            }
        }
        md::Command::ExecuteIndirect { buffer, range } => {
            push_access(&mut out, *buffer, Access::Read);
            let slots = capture
                .frames
                .get(&frame)
                .and_then(|entry| entry.indirect_commands.get(buffer))
                .map_or(0, Vec::len);
            let range = match range {
                md::IndirectRange::Range { location, length } => Some((
                    *location as usize,
                    (*location as usize).saturating_add(*length as usize),
                )),
                md::IndirectRange::Buffer {
                    buffer: range_buffer,
                    offset,
                } => {
                    push_access(&mut out, *range_buffer, Access::Read);
                    range_from_buffer(capture, frame, *range_buffer, *offset)
                }
            };
            if let Some((start, end)) = range {
                let (start, end) = (start.min(slots), end.min(slots));
                indirect_command_accesses(capture, frame, *buffer, Some((start, end)), &mut out);
            } else {
                indirect_command_accesses(capture, frame, *buffer, None, &mut out);
            }
        }
        md::Command::BuildAccelerationStructure {
            destination,
            descriptor,
            scratch_buffer,
            ..
        } => {
            acceleration_descriptor_accesses(descriptor, &mut out);
            push_access(&mut out, *scratch_buffer, Access::Write);
            push_access(&mut out, *destination, Access::Write);
        }
        md::Command::RefitAccelerationStructure {
            source,
            descriptor,
            destination,
            scratch_buffer,
            ..
        } => {
            acceleration_descriptor_accesses(descriptor, &mut out);
            if let Some(scratch_buffer) = scratch_buffer {
                push_access(&mut out, *scratch_buffer, Access::Write);
            }
            match destination {
                Some(destination) => {
                    push_access(&mut out, *source, Access::Read);
                    push_access(&mut out, *destination, Access::Write);
                }
                None => push_access(&mut out, *source, Access::ReadWrite),
            }
        }
        md::Command::CopyAccelerationStructure {
            source,
            destination,
        }
        | md::Command::CopyAndCompactAccelerationStructure {
            source,
            destination,
        } => {
            push_access(&mut out, *source, Access::Read);
            push_access(&mut out, *destination, Access::Write);
        }
        md::Command::WriteCompactedAccelerationStructureSize {
            acceleration_structure,
            buffer,
            ..
        } => {
            push_access(&mut out, *acceleration_structure, Access::Read);
            push_access(&mut out, *buffer, Access::Write);
        }
        md::Command::SetRenderAccelerationStructure {
            acceleration_structure: Some(id),
            ..
        }
        | md::Command::SetComputeAccelerationStructure {
            acceleration_structure: Some(id),
            ..
        }
        | md::Command::SetRenderVisibleFunctionTable {
            table: Some(id), ..
        }
        | md::Command::SetRenderIntersectionFunctionTable {
            table: Some(id), ..
        }
        | md::Command::SetComputeVisibleFunctionTable {
            table: Some(id), ..
        }
        | md::Command::SetComputeIntersectionFunctionTable {
            table: Some(id), ..
        } => {
            push_access(&mut out, *id, Access::Read);
        }
        _ => {}
    }
    out
}

fn range_from_buffer(
    capture: &Capture,
    frame: u32,
    buffer: ObjectId,
    offset: u64,
) -> Option<(usize, usize)> {
    let data = capture.content(frame, buffer, ContentStage::Start)?;
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(8)?;
    let bytes = data.get(start..end)?;
    let location = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    let length = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    Some((
        location as usize,
        (location as usize).saturating_add(length as usize),
    ))
}

pub fn usage_text(capture: &Capture, frame: u32, resource: ObjectId) -> Result<String, Error> {
    let query = query_frame(capture, frame);
    let usage = crate::usage(&query, resource).map_err(|_| Error::MissingResource {
        path: capture.path.clone(),
        resource: resource.raw(),
    })?;
    Ok(crate::adapter::query_report::usage_text(&usage))
}

struct MetalState {
    render_pass_active: bool,
    render_targets: Vec<Option<ObjectId>>,
    depth_target: Option<ObjectId>,
    stencil_target: Option<ObjectId>,
    render_pipeline: Option<ObjectId>,
    compute_pipeline: Option<ObjectId>,
    depth_stencil_state: Option<ObjectId>,
    vertex_buffers: BTreeMap<u32, (Option<ObjectId>, u64)>,
    fragment_buffers: BTreeMap<u32, (Option<ObjectId>, u64)>,
    compute_buffers: BTreeMap<u32, (Option<ObjectId>, u64)>,
    vertex_bytes: BTreeMap<u32, usize>,
    fragment_bytes: BTreeMap<u32, usize>,
    compute_bytes: BTreeMap<u32, usize>,
    viewport: Option<md::Viewport>,
    scissor: Option<md::ScissorRect>,
    blend_color: Option<[f32; 4]>,
    cull_mode: Option<u32>,
    winding: Option<u32>,
    fill_mode: Option<u32>,
    depth_bias: f32,
    slope_scale: f32,
    depth_bias_clamp: f32,
    depth_clip: bool,
    stencil_front_reference: u32,
    stencil_back_reference: u32,
    argument_states: BTreeMap<ObjectId, md::ArgumentTableState>,
    render_arguments: [Option<ObjectId>; 5],
    compute_argument: Option<ObjectId>,
    machine_learning_pipeline: Option<ObjectId>,
    machine_learning_argument: Option<ObjectId>,
    render_indirect_buffers: [BTreeMap<u32, ObjectId>; 5],
    compute_indirect_buffers: BTreeMap<u32, ObjectId>,
}

impl MetalState {
    fn refresh_argument_buffers(&mut self, capture: &Capture) {
        self.vertex_buffers.clear();
        self.fragment_buffers.clear();
        self.compute_buffers.clear();
        self.render_indirect_buffers = std::array::from_fn(|_| BTreeMap::new());
        self.compute_indirect_buffers.clear();
        for (stage, slot) in self.render_arguments.iter().enumerate() {
            let Some(table) = slot else {
                continue;
            };
            let Some(state) = self.argument_states.get(table) else {
                continue;
            };
            for (index, binding) in &state.buffers {
                if let md::ArgumentBufferBinding::Resource { resource } = binding
                    && is_indirect_command_buffer(capture, *resource)
                {
                    self.render_indirect_buffers[stage].insert(*index, *resource);
                }
                let target = match stage {
                    0 => Some(&mut self.vertex_buffers),
                    1 => Some(&mut self.fragment_buffers),
                    _ => None,
                };
                let Some(target) = target else {
                    continue;
                };
                let entry = match binding {
                    md::ArgumentBufferBinding::Cleared => (None, 0),
                    md::ArgumentBufferBinding::Resource { resource } => {
                        match capture
                            .resources
                            .get(resource)
                            .map(|entry| &entry.resource.kind)
                        {
                            Some(md::ResourceKind::Buffer(_)) => (Some(*resource), 0),
                            _ => (None, 0),
                        }
                    }
                    md::ArgumentBufferBinding::Address { buffer, offset, .. } => {
                        (Some(*buffer), *offset)
                    }
                };
                target.insert(*index, entry);
            }
        }
        if let Some(table) = self.compute_argument
            && let Some(state) = self.argument_states.get(&table)
        {
            for (index, binding) in &state.buffers {
                if let md::ArgumentBufferBinding::Resource { resource } = binding
                    && is_indirect_command_buffer(capture, *resource)
                {
                    self.compute_indirect_buffers.insert(*index, *resource);
                }
                let entry = match binding {
                    md::ArgumentBufferBinding::Cleared => (None, 0),
                    md::ArgumentBufferBinding::Resource { resource } => {
                        match capture
                            .resources
                            .get(resource)
                            .map(|entry| &entry.resource.kind)
                        {
                            Some(md::ResourceKind::Buffer(_)) => (Some(*resource), 0),
                            _ => (None, 0),
                        }
                    }
                    md::ArgumentBufferBinding::Address { buffer, offset, .. } => {
                        (Some(*buffer), *offset)
                    }
                };
                self.compute_buffers.insert(*index, entry);
            }
        }
    }

    fn indirect_command_buffers(&self) -> Vec<(&'static str, u32, ObjectId)> {
        let mut bindings = Vec::new();
        for (stage, buckets) in self.render_indirect_buffers.iter().enumerate() {
            for (slot, resource) in buckets {
                bindings.push((RENDER_ARGUMENT_STAGES[stage], *slot, *resource));
            }
        }
        for (slot, resource) in &self.compute_indirect_buffers {
            bindings.push(("compute", *slot, *resource));
        }
        bindings
    }
}

fn metal_state(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Result<(MetalState, &md::Command), Error> {
    let commands: Vec<&md::Command> = capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands.iter().collect())
        .unwrap_or_default();
    if event == 0 || event as usize > commands.len() {
        return Err(Error::MissingEvent {
            path: capture.path.clone(),
            event,
        });
    }
    let mut state = MetalState {
        render_pass_active: false,
        render_targets: Vec::new(),
        depth_target: None,
        stencil_target: None,
        render_pipeline: None,
        compute_pipeline: None,
        depth_stencil_state: None,
        vertex_buffers: BTreeMap::new(),
        fragment_buffers: BTreeMap::new(),
        compute_buffers: BTreeMap::new(),
        vertex_bytes: BTreeMap::new(),
        fragment_bytes: BTreeMap::new(),
        compute_bytes: BTreeMap::new(),
        viewport: None,
        scissor: None,
        blend_color: None,
        cull_mode: None,
        winding: None,
        fill_mode: None,
        depth_bias: 0.0,
        slope_scale: 0.0,
        depth_bias_clamp: 0.0,
        depth_clip: true,
        stencil_front_reference: 0,
        stencil_back_reference: 0,
        argument_states: BTreeMap::new(),
        render_arguments: [None; 5],
        compute_argument: None,
        machine_learning_pipeline: None,
        machine_learning_argument: None,
        render_indirect_buffers: std::array::from_fn(|_| BTreeMap::new()),
        compute_indirect_buffers: BTreeMap::new(),
    };
    for command in commands.iter().take(event as usize) {
        match command {
            md::Command::BeginRenderPass(desc) => {
                state.render_pass_active = true;
                state.render_targets = desc
                    .color_attachments
                    .iter()
                    .map(|attachment| attachment.as_ref().map(|attachment| attachment.texture))
                    .collect();
                state.depth_target = desc
                    .depth_attachment
                    .as_ref()
                    .map(|attachment| attachment.texture);
                state.stencil_target = desc
                    .stencil_attachment
                    .as_ref()
                    .map(|attachment| attachment.texture);
                state.render_pipeline = None;
                state.depth_stencil_state = None;
                state.vertex_buffers.clear();
                state.fragment_buffers.clear();
                state.vertex_bytes.clear();
                state.fragment_bytes.clear();
                state.viewport = None;
                state.scissor = None;
                state.blend_color = None;
                state.cull_mode = None;
                state.winding = None;
                state.fill_mode = None;
                state.depth_bias = 0.0;
                state.slope_scale = 0.0;
                state.depth_bias_clamp = 0.0;
                state.depth_clip = true;
                state.stencil_front_reference = 0;
                state.stencil_back_reference = 0;
                state.render_arguments = [None; 5];
                state.compute_argument = None;
                state.refresh_argument_buffers(capture);
            }
            md::Command::BeginCompute => {
                state.render_pass_active = false;
                state.compute_pipeline = None;
                state.compute_buffers.clear();
                state.compute_bytes.clear();
                state.compute_argument = None;
                state.render_arguments = [None; 5];
                state.refresh_argument_buffers(capture);
            }
            md::Command::BeginBlit => {
                state.render_pass_active = false;
                state.compute_argument = None;
                state.render_arguments = [None; 5];
                state.refresh_argument_buffers(capture);
            }
            md::Command::BeginAccelerationStructure => {
                state.render_pass_active = false;
                state.compute_argument = None;
                state.render_arguments = [None; 5];
                state.refresh_argument_buffers(capture);
            }
            md::Command::BeginMachineLearning => {
                state.render_pass_active = false;
                state.compute_argument = None;
                state.render_arguments = [None; 5];
                state.refresh_argument_buffers(capture);
                state.machine_learning_pipeline = None;
                state.machine_learning_argument = None;
            }
            md::Command::EndEncoding => {
                state.render_pass_active = false;
                state.compute_argument = None;
                state.render_arguments = [None; 5];
                state.refresh_argument_buffers(capture);
            }
            md::Command::SetRenderPipelineState(pipeline) => state.render_pipeline = *pipeline,
            md::Command::SetComputePipelineState(pipeline) => state.compute_pipeline = *pipeline,
            md::Command::SetMachineLearningPipelineState(pipeline) => {
                state.machine_learning_pipeline = *pipeline;
            }
            md::Command::SetMachineLearningArgumentTable(table) => {
                state.machine_learning_argument = *table;
            }
            md::Command::SetDepthStencilState(value) => state.depth_stencil_state = *value,
            md::Command::SetRenderArgumentTable { stages, table } => {
                for (bit, slot) in state.render_arguments.iter_mut().enumerate() {
                    if stages & (1 << bit) != 0 {
                        *slot = Some(*table);
                    }
                }
                state.refresh_argument_buffers(capture);
            }
            md::Command::SetComputeArgumentTable(table) => {
                state.compute_argument = *table;
                state.refresh_argument_buffers(capture);
            }
            md::Command::SetArgumentTableState {
                table,
                state: contents,
            } => {
                state.argument_states.insert(*table, contents.clone());
                state.refresh_argument_buffers(capture);
            }
            md::Command::SetVertexBuffer {
                index,
                resource,
                offset,
            } => {
                state.vertex_buffers.insert(*index, (*resource, *offset));
            }
            md::Command::SetFragmentBuffer {
                index,
                resource,
                offset,
            } => {
                state.fragment_buffers.insert(*index, (*resource, *offset));
            }
            md::Command::SetComputeBuffer {
                index,
                resource,
                offset,
            } => {
                state.compute_buffers.insert(*index, (*resource, *offset));
            }
            md::Command::SetVertexBytes { index, data } => {
                state.vertex_bytes.insert(*index, data.len());
            }
            md::Command::SetFragmentBytes { index, data } => {
                state.fragment_bytes.insert(*index, data.len());
            }
            md::Command::SetComputeBytes { index, data } => {
                state.compute_bytes.insert(*index, data.len());
            }
            md::Command::SetViewport(viewport) => state.viewport = Some(*viewport),
            md::Command::SetScissorRect(rect) => state.scissor = Some(*rect),
            md::Command::SetBlendColor(color) => state.blend_color = Some(*color),
            md::Command::SetCullMode(mode) => state.cull_mode = Some(*mode),
            md::Command::SetFrontFacingWinding(winding) => state.winding = Some(*winding),
            md::Command::SetTriangleFillMode(mode) => state.fill_mode = Some(*mode),
            md::Command::SetDepthBias {
                depth_bias,
                slope_scale,
                clamp,
            } => {
                state.depth_bias = *depth_bias;
                state.slope_scale = *slope_scale;
                state.depth_bias_clamp = *clamp;
            }
            md::Command::SetDepthClipMode(mode) => {
                state.depth_clip = md::names::depth_clip(*mode);
            }
            md::Command::SetStencilReferenceValue(value) => {
                state.stencil_front_reference = *value;
                state.stencil_back_reference = *value;
            }
            md::Command::SetStencilFrontBackReferenceValue { front, back } => {
                state.stencil_front_reference = *front;
                state.stencil_back_reference = *back;
            }
            _ => {}
        }
    }
    Ok((state, commands[event as usize - 1]))
}

pub fn event_image(capture: &Capture, frame: u32, event: u32) -> Result<Option<ObjectId>, Error> {
    let (state, _) = metal_state(capture, frame, event)?;
    if !state.render_pass_active {
        return Ok(None);
    }
    Ok(state
        .render_targets
        .iter()
        .flatten()
        .next()
        .copied()
        .or(state.depth_target)
        .or(state.stencil_target))
}

pub fn draw_report(capture: &Capture, frame: u32, event: u32) -> Result<crate::DrawReport, Error> {
    let (state, command) = metal_state(capture, frame, event)?;
    let mut report = crate::DrawReport::new(
        frame,
        event,
        crate::adapter::metal::command_description(command),
    );
    let machine_learning = matches!(command, md::Command::DispatchNetwork { .. });
    let compute = matches!(
        command,
        md::Command::DispatchThreadgroups { .. }
            | md::Command::DispatchThreads { .. }
            | md::Command::DispatchThreadgroupsIndirect { .. }
            | md::Command::DispatchThreadsIndirect { .. }
            | md::Command::DispatchThreadsPerTile { .. }
            | md::Command::ExecuteIndirect { .. }
    ) && state.compute_pipeline.is_some()
        && state.render_pipeline.is_none();
    report.pipeline = if machine_learning {
        state.machine_learning_pipeline
    } else if compute {
        state.compute_pipeline
    } else {
        state.render_pipeline
    };
    if machine_learning
        && let Some(pipeline_id) = state.machine_learning_pipeline
        && let Some(pipeline) = capture.machine_learning_pipelines.get(&pipeline_id)
    {
        report.pipeline_kind = Some("pipeline-machine-learning".to_owned());
        report.pipeline_detail = Some(format!(
            "function={} heap={} bindings={}",
            function_reference(capture, pipeline.function),
            pipeline.intermediates_heap_size,
            pipeline.bindings.len()
        ));
    }
    if let Some(pipeline_id) = state.render_pipeline
        && !compute
        && !machine_learning
        && let Some(pipeline) = capture.render_pipelines.get(&pipeline_id)
    {
        report.pipeline_kind = Some("pipeline-render".to_owned());
        match pipeline {
            md::RenderPipelineDesc::Vertex(pipeline) => {
                let vertex = function_reference(capture, pipeline.vertex_function);
                let fragment = pipeline
                    .fragment_function
                    .map_or_else(|| "none".to_owned(), |id| function_reference(capture, id));
                let attributes = pipeline.vertex_descriptor.as_ref().map_or(0, |descriptor| {
                    descriptor.attributes.iter().filter(|a| a.is_some()).count()
                });
                let layouts = pipeline
                    .vertex_descriptor
                    .as_ref()
                    .map_or(0, |descriptor| descriptor.layouts.len());
                let blend_targets = pipeline
                    .color_attachments
                    .iter()
                    .flatten()
                    .filter(|attachment| attachment.blending_state == md::BLEND_STATE_ENABLED)
                    .count();
                report.pipeline_detail = Some(format!(
                    "vertex={vertex} fragment={fragment} samples={} topology={} colors={} blendTargets={blend_targets} attributes={attributes} layouts={layouts} alphaToCoverage={} raster={}",
                    pipeline.sample_count,
                    pipeline.input_primitive_topology,
                    pipeline.color_attachments.iter().flatten().count(),
                    pipeline.alpha_to_coverage_enabled,
                    pipeline.rasterization_enabled
                ));
            }
            md::RenderPipelineDesc::Mesh(pipeline) => {
                let object = pipeline
                    .object_function
                    .map_or_else(|| "none".to_owned(), |id| function_reference(capture, id));
                let mesh = pipeline
                    .mesh_function
                    .map_or_else(|| "none".to_owned(), |id| function_reference(capture, id));
                let fragment = pipeline
                    .fragment_function
                    .map_or_else(|| "none".to_owned(), |id| function_reference(capture, id));
                report.pipeline_detail = Some(format!(
                    "object={object} mesh={mesh} fragment={fragment} samples={} colors={} payload={} alphaToCoverage={} raster={}",
                    pipeline.sample_count,
                    pipeline.color_attachments.iter().flatten().count(),
                    pipeline.payload_memory_length,
                    pipeline.alpha_to_coverage_enabled,
                    pipeline.rasterization_enabled
                ));
            }
            md::RenderPipelineDesc::Tile(pipeline) => {
                let tile = function_reference(capture, pipeline.tile_function);
                report.pipeline_detail = Some(format!(
                    "tile={tile} samples={} colors={} matchesTile={} maxThreads={}",
                    pipeline.sample_count,
                    pipeline.color_attachments.iter().flatten().count(),
                    pipeline.threadgroup_size_matches_tile_size,
                    pipeline.max_total_threads_per_threadgroup
                ));
            }
        }
    } else if compute
        && let Some(pipeline) = state.compute_pipeline
        && let Some(desc) = capture.compute_pipelines.get(&pipeline)
    {
        report.pipeline_kind = Some("pipeline-compute".to_owned());
        report.pipeline_detail = Some(format!(
            "function={}",
            function_reference(capture, desc.function)
        ));
    }
    for (slot, target) in state.render_targets.iter().enumerate() {
        let Some(target) = target else {
            continue;
        };
        report.render_targets.push(AttachmentReport {
            label: format!("color[{slot}]"),
            resource: Some(*target),
        });
    }
    if let Some(depth) = state.depth_target.or(state.stencil_target) {
        report.depth = Some(AttachmentReport {
            label: "depth".to_owned(),
            resource: Some(depth),
        });
    }
    for (stage, buffers) in [
        ("vertex", &state.vertex_buffers),
        ("fragment", &state.fragment_buffers),
        ("compute", &state.compute_buffers),
    ] {
        for (slot, (resource, offset)) in buffers {
            let Some(resource) = resource else {
                continue;
            };
            report.bindings.push(crate::BindingReport {
                stage,
                kind: "buffer",
                set: 0,
                binding: *slot,
                name: String::new(),
                resource: Some(*resource),
                offset: *offset,
                size: None,
                detail: None,
                access: None,
            });
        }
    }
    report.stencil_ref = state.stencil_front_reference;
    if state.stencil_back_reference != state.stencil_front_reference {
        report.extra.push(format!(
            "stencil-back-reference {}",
            state.stencil_back_reference
        ));
    }
    if let Some(viewport) = state.viewport {
        report.viewport_rects.push(ViewportStateReport {
            x: viewport.origin_x,
            y: viewport.origin_y,
            width: viewport.width,
            height: viewport.height,
            min_depth: viewport.znear,
            max_depth: viewport.zfar,
        });
    }
    if let Some(rect) = state.scissor {
        let coordinate = |value: u64| i32::try_from(value).unwrap_or(i32::MAX);
        report.scissor_rects.push(ScissorStateReport {
            left: coordinate(rect.x),
            top: coordinate(rect.y),
            right: coordinate(rect.x.saturating_add(rect.width)),
            bottom: coordinate(rect.y.saturating_add(rect.height)),
        });
    }
    if let Some(pipeline_id) = state.render_pipeline
        && !compute
        && !machine_learning
        && let Some(pipeline) = capture.render_pipelines.get(&pipeline_id)
    {
        let graphics = match pipeline {
            md::RenderPipelineDesc::Vertex(pipeline) => Some((
                pipeline.color_attachments.as_slice(),
                pipeline.alpha_to_coverage_enabled,
                pipeline.sample_count,
            )),
            md::RenderPipelineDesc::Mesh(pipeline) => Some((
                pipeline.color_attachments.as_slice(),
                pipeline.alpha_to_coverage_enabled,
                pipeline.sample_count,
            )),
            md::RenderPipelineDesc::Tile(_) => None,
        };
        if let Some((attachments, alpha_to_coverage, sample_count)) = graphics {
            report.rasterizer = Some(RasterizerStateReport {
                fill: md::names::triangle_fill_mode(state.fill_mode.unwrap_or(0))
                    .unwrap_or("?")
                    .to_owned(),
                cull: md::names::cull_mode(state.cull_mode.unwrap_or(0))
                    .unwrap_or("?")
                    .to_owned(),
                front_ccw: md::names::front_ccw(state.winding.unwrap_or(0)),
                depth_bias: f64::from(state.depth_bias),
                depth_bias_clamp: Some(f64::from(state.depth_bias_clamp)),
                slope_scaled_depth_bias: Some(f64::from(state.slope_scale)),
                depth_clip: Some(state.depth_clip),
                scissor: Some(true),
                multisample: Some(sample_count > 1),
                antialiased_line: None,
                forced_samples: 0,
                conservative: 0,
            });
            report.blend = Some(BlendStateReport {
                alpha_to_coverage,
                independent: None,
                sample_mask: None,
                targets: attachments
                    .iter()
                    .enumerate()
                    .filter_map(|(index, attachment)| {
                        let attachment = (*attachment)?;
                        Some(BlendTargetReport {
                            index: index as u32,
                            enabled: md::names::blend_enabled(attachment.blending_state),
                            logic_op_enabled: false,
                            src_color: md::names::blend_factor(attachment.source_rgb_blend_factor)
                                .unwrap_or("?")
                                .to_owned(),
                            dst_color: md::names::blend_factor(
                                attachment.destination_rgb_blend_factor,
                            )
                            .unwrap_or("?")
                            .to_owned(),
                            color_op: md::names::blend_operation(attachment.rgb_blend_operation)
                                .unwrap_or("?")
                                .to_owned(),
                            src_alpha: md::names::blend_factor(
                                attachment.source_alpha_blend_factor,
                            )
                            .unwrap_or("?")
                            .to_owned(),
                            dst_alpha: md::names::blend_factor(
                                attachment.destination_alpha_blend_factor,
                            )
                            .unwrap_or("?")
                            .to_owned(),
                            alpha_op: md::names::blend_operation(attachment.alpha_blend_operation)
                                .unwrap_or("?")
                                .to_owned(),
                            write_mask: md::names::color_write_mask(attachment.write_mask),
                            logic_op: "NO_OP".to_owned(),
                        })
                    })
                    .collect(),
            });
        }
    }
    if let Some(state_id) = state.depth_stencil_state
        && let Some(desc) = capture.depth_stencil_states.get(&state_id)
    {
        let face = |stencil: &md::StencilDesc| StencilFaceReport {
            fail: md::names::stencil_operation(stencil.stencil_failure_operation)
                .unwrap_or("?")
                .to_owned(),
            pass: md::names::stencil_operation(stencil.depth_stencil_pass_operation)
                .unwrap_or("?")
                .to_owned(),
            zfail: md::names::stencil_operation(stencil.depth_failure_operation)
                .unwrap_or("?")
                .to_owned(),
            compare: md::names::compare_function(stencil.stencil_compare_function)
                .unwrap_or("?")
                .to_owned(),
        };
        report.depth_stencil = Some(DepthStencilStateReport {
            depth_test: desc.depth_compare_function != 7,
            depth_write: desc.depth_write_enabled,
            depth_compare: md::names::compare_function(desc.depth_compare_function)
                .unwrap_or("?")
                .to_owned(),
            depth_bounds_test: None,
            stencil_test: desc.front.stencil_compare_function != 7
                || desc.back.stencil_compare_function != 7,
            stencil_read_mask: desc.front.read_mask.min(u32::from(u8::MAX)) as u8,
            stencil_write_mask: desc.front.write_mask.min(u32::from(u8::MAX)) as u8,
            front: face(&desc.front),
            back: face(&desc.back),
        });
    }
    report.topology = match command {
        md::Command::DrawPrimitives(draw) => Some(draw.primitive_type),
        md::Command::DrawIndexedPrimitives(draw) => Some(draw.primitive_type),
        md::Command::DrawPatches(_) | md::Command::DrawIndexedPatches(_) => None,
        md::Command::DrawPrimitivesIndirect { primitive_type, .. }
        | md::Command::DrawIndexedPrimitivesIndirect { primitive_type, .. } => {
            Some(*primitive_type)
        }
        md::Command::DrawMeshThreadgroups { .. }
        | md::Command::DrawMeshThreads { .. }
        | md::Command::DrawMeshThreadgroupsIndirect { .. } => None,
        _ => state
            .render_pipeline
            .and_then(|id| capture.render_pipelines.get(&id))
            .and_then(|pipeline| match pipeline {
                md::RenderPipelineDesc::Vertex(pipeline) => Some(pipeline.input_primitive_topology),
                md::RenderPipelineDesc::Mesh(_) | md::RenderPipelineDesc::Tile(_) => None,
            }),
    };
    report.viewports = usize::from(state.viewport.is_some());
    report.scissors = usize::from(state.scissor.is_some());
    report.blend_factor = state.blend_color;
    report.index_buffer = match command {
        md::Command::DrawIndexedPrimitives(draw) => draw.index_buffer.map(|resource| IndexStream {
            resource,
            offset: draw.index_buffer_offset,
            format: draw.index_type,
        }),
        md::Command::DrawIndexedPatches(draw) => Some(IndexStream {
            resource: draw.control_point_index_buffer,
            offset: draw.control_point_index_buffer_offset,
            format: state
                .render_pipeline
                .and_then(|id| capture.render_pipelines.get(&id))
                .and_then(|pipeline| match pipeline {
                    md::RenderPipelineDesc::Vertex(pipeline) => {
                        pipeline.tessellation.as_ref().map(|tessellation| {
                            tessellation.control_point_index_type.saturating_sub(1)
                        })
                    }
                    md::RenderPipelineDesc::Mesh(_) | md::RenderPipelineDesc::Tile(_) => None,
                })
                .unwrap_or(0),
        }),
        md::Command::DrawIndexedPrimitivesIndirect {
            index_type,
            index_buffer,
            index_buffer_offset,
            ..
        } => index_buffer.map(|resource| IndexStream {
            resource,
            offset: *index_buffer_offset,
            format: *index_type,
        }),
        _ => None,
    };
    let layout = state
        .render_pipeline
        .and_then(|id| capture.render_pipelines.get(&id))
        .and_then(|pipeline| match pipeline {
            md::RenderPipelineDesc::Vertex(pipeline) => pipeline.vertex_descriptor.as_ref(),
            md::RenderPipelineDesc::Mesh(_) | md::RenderPipelineDesc::Tile(_) => None,
        });
    for (slot, (resource, offset)) in &state.vertex_buffers {
        let Some(resource) = resource else {
            continue;
        };
        let stride = layout
            .and_then(|descriptor| descriptor.layouts.get(*slot as usize))
            .map_or(0, |layout| layout.stride);
        report.vertex_buffers.push(VertexStream {
            binding: *slot,
            resource: *resource,
            offset: *offset,
            size: None,
            stride,
        });
    }
    report.extra.push(format!(
        "depth-stencil-state {}",
        state
            .depth_stencil_state
            .map_or_else(|| "none".to_owned(), crate::adapter::format::reference)
    ));
    if let Some(cull) = state.cull_mode {
        report.extra.push(format!("cull-mode {cull}"));
    }
    if let Some(winding) = state.winding {
        report.extra.push(format!("front-facing-winding {winding}"));
    }
    if let Some(fill) = state.fill_mode {
        report.extra.push(format!("triangle-fill-mode {fill}"));
    }
    if !state.vertex_bytes.is_empty() {
        let bytes = state
            .vertex_bytes
            .iter()
            .map(|(index, len)| format!("{index}:{len}"))
            .collect::<Vec<_>>()
            .join(",");
        report.extra.push(format!("vertex-bytes {bytes}"));
    }
    if !state.fragment_buffers.is_empty() {
        let count = state
            .fragment_buffers
            .values()
            .filter(|(resource, _)| resource.is_some())
            .count();
        report.extra.push(format!("fragment-buffers {count}"));
    }
    if !state.fragment_bytes.is_empty() {
        let bytes = state
            .fragment_bytes
            .iter()
            .map(|(index, len)| format!("{index}:{len}"))
            .collect::<Vec<_>>()
            .join(",");
        report.extra.push(format!("fragment-bytes {bytes}"));
    }
    let indirect_bindings = state.indirect_command_buffers();
    for (stage, slot, resource) in &indirect_bindings {
        report.extra.push(format!(
            "indirect-command-buffer {stage} {slot} resource {}",
            crate::adapter::format::reference(*resource)
        ));
    }
    let mut accesses = command_accesses(capture, frame, command);
    for (_, _, resource) in &indirect_bindings {
        push_access(&mut accesses, *resource, Access::ReadWrite);
    }
    let unique: BTreeSet<u32> = accesses
        .iter()
        .map(|access| access.resource.raw())
        .collect();
    report.resources = unique.into_iter().map(ObjectId::from_raw).collect();
    Ok(report)
}

pub fn draw_text(capture: &Capture, frame: u32, event: u32) -> Result<String, Error> {
    let report = draw_report(capture, frame, event)?;
    Ok(crate::adapter::query_report::draw_text(&report))
}

pub fn history_text(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        false,
        false,
    )
}

pub fn history_json(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        false,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn history_text_dynamic(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        true,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn history_json_dynamic(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        true,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn history_output(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
    dynamic: bool,
    json: bool,
) -> Result<String, Error> {
    let resource = match id {
        Some(id) => ObjectId::from_raw(id),
        None => capture
            .presented_image(frame)
            .ok_or_else(|| Error::NoPresentedImage(capture.path.clone()))?,
    };
    if !capture.resources.contains_key(&resource) {
        return Err(Error::MissingResource {
            path: capture.path.clone(),
            resource: resource.raw(),
        });
    }
    let query = if dynamic {
        let traces = super::access::probe_frame(capture, frame)?;
        query_frame_with_access(capture, frame, &traces)
    } else {
        query_frame(capture, frame)
    };
    let request = HistoryRequest {
        image: resource,
        x,
        y,
        mip_level: mip,
        array_layer: layer,
        aspect,
    };
    let mut history = crate::history(&query, request, None, None)
        .map_err(|error| map_history_error(error, &capture.path, resource, aspect))?;
    let selection = Selection {
        mip_level: mip,
        array_layer: layer,
        sample: 0,
        aspect: Some(crate::adapter::selection::AspectChoice::Aspect(aspect)),
        depth_slice: None,
    };
    history.initial = sample_pixel(
        capture,
        resource,
        ContentStage::Start,
        frame,
        selection,
        x,
        y,
    )?;
    let initial_snapshot = capture
        .content(frame, resource, ContentStage::Start)
        .map(|data| {
            pixel_readings(capture, resource, data, selection, x, y)
                .map(crate::adapter::history::snapshot_from_readings)
        })
        .transpose()?;
    crate::adapter::history::populate_unprobed(&mut history, events_limit);
    let plans = vec![crate::adapter::history::ProbePlan::default(); history.entries.len()];
    let replay = |event: u32, resources: &[ObjectId]| {
        let mut contents = BTreeMap::new();
        for &probe in resources {
            let data = lampas_metal::event_content(capture, frame, event, probe, false)?;
            contents.insert(probe, data);
        }
        Ok(contents)
    };
    if let Err(error) = crate::adapter::history::probe(
        &mut history,
        initial_snapshot,
        &plans,
        replay,
        |probe_resource, probe_aspect, data| {
            pixel_readings(
                capture,
                probe_resource,
                data,
                Selection {
                    aspect: Some(crate::adapter::selection::AspectChoice::Aspect(
                        probe_aspect,
                    )),
                    ..selection
                },
                x,
                y,
            )
            .map(Some)
        },
    ) {
        history
            .notes
            .push(format!("replay probe unavailable: {error}"));
    }
    if dynamic {
        for writer in &mut history.writers {
            if let Some(detail) = query
                .event(writer.event)
                .and_then(|event| event.dynamic_access(resource))
            {
                writer.elements = detail.elements.clone();
                writer.ranges = detail.ranges.clone();
            }
        }
        for entry in &mut history.entries {
            if let Some(detail) = query
                .event(entry.writer.event)
                .and_then(|event| event.dynamic_access(resource))
            {
                entry.writer.elements = detail.elements.clone();
                entry.writer.ranges = detail.ranges.clone();
            }
        }
    }
    let mut out = if json {
        crate::serde_support::json(&history)?
    } else {
        crate::adapter::query_report::history_text(&history)
    };
    if validate {
        let output = lampas_metal::replay(
            capture,
            frame,
            &lampas_metal::ReplayOptions {
                compare: false,
                validate: true,
                boundary: None,
                target: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        if let Some(validation) = output.comparison.validation {
            if !json {
                use std::fmt::Write as _;
                let _ = writeln!(out, "validation errors {}", validation.errors);
                for message in &validation.messages {
                    let _ = writeln!(out, "validation {message}");
                }
            }
            if validation.errors > 0 {
                return Err(Error::MetalValidation {
                    count: validation.errors,
                    messages: validation.messages.join("\n"),
                });
            }
        }
    }
    Ok(out)
}

fn map_history_error(
    error: QueryError,
    path: &std::path::Path,
    resource: ObjectId,
    aspect: ImageAspect,
) -> Error {
    match error {
        QueryError::MissingResource(_) => Error::MissingResource {
            path: path.to_path_buf(),
            resource: resource.raw(),
        },
        QueryError::NotImage(_) => metal_error(format!(
            "Metal resource {} is a buffer and has no pixels",
            resource.raw()
        )),
        QueryError::UnreadableFormat { image, format } => metal_error(format!(
            "Metal texture {} uses format {format}, which pixel history cannot read",
            image.raw()
        )),
        QueryError::MissingSubresource { image, mip, layer } => Error::MissingSubresource {
            id: image.raw(),
            mip,
            layer,
        },
        QueryError::PixelOutside {
            extent, mip, x, y, ..
        } => metal_error(format!(
            "pixel {x},{y} is outside {}x{} mip {mip}",
            extent[0], extent[1]
        )),
        QueryError::MissingAspect { image, .. } => Error::MissingSubresourceAspect {
            id: image.raw(),
            mip: 0,
            layer: 0,
            aspect: aspect.name(),
        },
    }
}

pub fn sample_pixel(
    capture: &Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    selection: Selection,
    x: u32,
    y: u32,
) -> Result<Option<[f32; 4]>, Error> {
    let Some(data) = capture.content(frame, resource, stage) else {
        return Ok(None);
    };
    let readings = pixel_readings(capture, resource, data, selection, x, y)?;
    Ok(readings.first().map(|reading| {
        let value = reading.value();
        [
            value[0] as f32,
            value[1] as f32,
            value[2] as f32,
            value[3] as f32,
        ]
    }))
}

pub fn pixel_readings(
    capture: &Capture,
    resource: ObjectId,
    data: &[u8],
    selection: Selection,
    x: u32,
    y: u32,
) -> Result<Vec<crate::HistoryReading>, Error> {
    let entry = capture.resource(resource)?;
    let md::ResourceKind::Texture(texture) = &entry.resource.kind else {
        return Err(metal_error(format!(
            "Metal resource {} is not a texture and has no pixels",
            resource.raw()
        )));
    };
    let format = layout::pixel_format(texture.pixel_format).ok_or_else(|| {
        metal_error(format!(
            "Metal texture format {} has no pixel decoder",
            texture.pixel_format
        ))
    })?;
    let primary = layout::primary_aspect(format).ok_or_else(|| {
        metal_error(format!(
            "Metal texture format {format} has no readable aspect"
        ))
    })?;
    let aspect = match selection.aspect {
        Some(crate::adapter::selection::AspectChoice::Aspect(aspect)) => aspect,
        Some(crate::adapter::selection::AspectChoice::Recombined) => {
            return Err(metal_error(format!(
                "Metal texture {resource} cannot recombine planes"
            )));
        }
        None => primary,
    };
    let aspect_layout = format
        .aspect_layout(aspect)
        .ok_or(Error::MissingSubresourceAspect {
            id: resource.raw(),
            mip: selection.mip_level,
            layer: selection.array_layer,
            aspect: aspect.name(),
        })?;
    let slices = layout::texture_layout(texture).map_err(metal_error)?;
    let samples = texture.sample_count.max(1);
    let mut readings = Vec::with_capacity(samples as usize);
    for sample in 0..samples {
        let slice = slices
            .iter()
            .find(|slice| {
                slice.mip == selection.mip_level
                    && slice.layer == selection.array_layer
                    && slice.sample == sample
            })
            .ok_or(Error::MissingSubresource {
                id: resource.raw(),
                mip: selection.mip_level,
                layer: selection.array_layer,
            })?;
        let start = usize::try_from(slice.offset)
            .map_err(|_| metal_error("Metal texture slice offset overflow"))?;
        let len = usize::try_from(slice.len)
            .map_err(|_| metal_error("Metal texture slice size overflow"))?;
        let bytes = data
            .get(start..start.saturating_add(len))
            .ok_or(Error::IncompleteContent(resource.raw()))?;
        readings.push(slice_reading(
            resource,
            format,
            aspect,
            aspect_layout,
            [slice.width, slice.height, slice.depth],
            slice.row_bytes,
            bytes,
            x,
            y,
        )?);
    }
    Ok(readings)
}

#[allow(clippy::too_many_arguments)]
fn slice_reading(
    resource: ObjectId,
    format: PixelFormat,
    aspect: ImageAspect,
    aspect_layout: lampas_image::AspectLayout,
    extent: [u32; 3],
    row_pitch: u32,
    bytes: &[u8],
    x: u32,
    y: u32,
) -> Result<crate::HistoryReading, Error> {
    let window = aspect_layout
        .texel_window(aspect, extent, x, y)
        .ok_or_else(|| {
            metal_error(format!(
                "Metal pixel {x},{y} lies outside {}x{}",
                extent[0], extent[1]
            ))
        })?;
    let offset = window
        .layer_offset(row_pitch)
        .ok_or_else(|| metal_error("Metal pixel offset overflow"))?;
    let offset = usize::try_from(offset)
        .map_err(|_| metal_error("Metal pixel offset does not fit this host"))?;
    let end = offset
        .checked_add(window.element_bytes as usize)
        .ok_or_else(|| metal_error("Metal pixel offset overflow"))?;
    let element = bytes
        .get(offset..end)
        .ok_or_else(|| metal_error("Metal texture content is truncated for the pixel"))?;
    let reading = lampas_frame::history::Reading::of(resource, element, format, aspect, window)
        .map_err(|error| metal_error(format!("Metal pixel read failed: {error}")))?;
    Ok(crate::HistoryReading::new(
        reading.bytes(),
        reading.value(),
        reading.channels(),
    ))
}

pub fn texel_data(
    capture: &Capture,
    resource: ObjectId,
    data: &[u8],
    selection: Selection,
    region: TexelRegion,
) -> Result<TexelData, Error> {
    let entry = capture.resource(resource)?;
    let md::ResourceKind::Texture(texture) = &entry.resource.kind else {
        return Err(metal_error(format!(
            "Metal resource {} is not a texture and has no texels",
            resource.raw()
        )));
    };
    let format = layout::pixel_format(texture.pixel_format).ok_or_else(|| {
        metal_error(format!(
            "Metal texture format {} has no pixel decoder",
            texture.pixel_format
        ))
    })?;
    let primary = layout::primary_aspect(format).ok_or_else(|| {
        metal_error(format!(
            "Metal texture format {format} has no readable aspect"
        ))
    })?;
    let aspect = match selection.aspect {
        Some(crate::adapter::selection::AspectChoice::Aspect(aspect)) => aspect,
        Some(crate::adapter::selection::AspectChoice::Recombined) => {
            return Err(metal_error(format!(
                "Metal texture {resource} cannot recombine planes"
            )));
        }
        None => primary,
    };
    let aspect_layout = format
        .aspect_layout(aspect)
        .ok_or(Error::MissingSubresourceAspect {
            id: resource.raw(),
            mip: selection.mip_level,
            layer: selection.array_layer,
            aspect: aspect.name(),
        })?;
    let slices = layout::texture_layout(texture).map_err(metal_error)?;
    let sample_count = texture.sample_count.max(1);
    if selection.sample >= sample_count {
        return Err(metal_error(format!(
            "Metal texture {} has no sample {}",
            resource.raw(),
            selection.sample
        )));
    }
    let slice = slices
        .iter()
        .find(|slice| {
            slice.mip == selection.mip_level
                && slice.layer == selection.array_layer
                && slice.sample == selection.sample
        })
        .ok_or(Error::MissingSubresource {
            id: resource.raw(),
            mip: selection.mip_level,
            layer: selection.array_layer,
        })?;
    let start = usize::try_from(slice.offset)
        .map_err(|_| metal_error("Metal texture slice offset overflow"))?;
    let len =
        usize::try_from(slice.len).map_err(|_| metal_error("Metal texture slice size overflow"))?;
    let slice_data = data
        .get(start..start.saturating_add(len))
        .ok_or(Error::IncompleteContent(resource.raw()))?;
    let mut extent = [slice.width, slice.height, slice.depth];
    let selected_data = match selection.depth_slice {
        Some(index) => {
            if aspect_layout.element_depth > 1 {
                return Err(metal_error(format!(
                    "Metal compressed 3D texture {} cannot be sliced by pixel depth",
                    resource.raw()
                )));
            }
            let depth = slice.depth;
            if depth < 2 {
                return Err(metal_error(format!(
                    "Metal texture is not volumetric: depth {depth}"
                )));
            }
            if index >= depth {
                return Err(metal_error(format!(
                    "Metal depth slice {index} is outside depth {depth}"
                )));
            }
            let plane_bytes = u64::from(slice.row_bytes)
                .checked_mul(u64::from(slice.rows))
                .ok_or_else(|| metal_error("Metal depth slice offset overflow"))?;
            let start = usize::try_from(
                plane_bytes
                    .checked_mul(u64::from(index))
                    .ok_or_else(|| metal_error("Metal depth slice offset overflow"))?,
            )
            .map_err(|_| metal_error("Metal depth slice offset does not fit this host"))?;
            let len = usize::try_from(plane_bytes)
                .map_err(|_| metal_error("Metal depth slice size does not fit this host"))?;
            let end = start
                .checked_add(len)
                .ok_or_else(|| metal_error("Metal depth slice offset overflow"))?;
            let bytes = slice_data
                .get(start..end)
                .ok_or(Error::IncompleteContent(resource.raw()))?;
            extent = [slice.width, slice.height, 1];
            bytes
        }
        None => slice_data,
    };
    let coordinates = region
        .coordinates(extent)
        .map_err(|error| metal_error(error.to_string()))?;
    let mut samples = Vec::with_capacity(coordinates.len());
    for (x, y) in coordinates {
        let reading = slice_reading(
            resource,
            format,
            aspect,
            aspect_layout,
            extent,
            slice.row_bytes,
            selected_data,
            x,
            y,
        )?;
        samples.push(TexelSample::new(x, y, aspect, &reading));
    }
    Ok(TexelData {
        format,
        aspect,
        extent,
        region: region.view(),
        samples,
    })
}

fn export_topology(primitive_type: u32) -> Result<u32, Error> {
    match primitive_type {
        0 => Ok(lampas_frame::vsgeom::TOPOLOGY_POINT_LIST),
        1 => Ok(lampas_frame::vsgeom::TOPOLOGY_LINE_LIST),
        2 => Ok(lampas_frame::vsgeom::TOPOLOGY_LINE_STRIP),
        3 => Ok(lampas_frame::vsgeom::TOPOLOGY_TRIANGLE_LIST),
        4 => Ok(lampas_frame::vsgeom::TOPOLOGY_TRIANGLE_STRIP),
        other => Err(metal_error(format!(
            "Metal mesh export cannot expand primitive type {other} into triangles, lines or points"
        ))),
    }
}

fn meshstage_event(capture: &Capture, frame: u32, event: u32) -> bool {
    lampas_metal::meshstage::is_meshstage_event(capture, frame, event)
}

fn tessellation_event(capture: &Capture, frame: u32, event: u32) -> bool {
    lampas_metal::tess::is_tess_event(capture, frame, event)
}

fn function_stage_io(
    capture: &Capture,
    function_id: ObjectId,
    stage: lampas_shader::reflect::ShaderStage,
) -> Option<crate::view::GeometryStageView> {
    let function = capture.functions.get(&function_id)?;
    let library = capture.libraries.get(&function.library)?;
    let io = if library.source {
        let source = std::str::from_utf8(&library.data).ok()?;
        let options = lampas_metal::msl_compile_options(library);
        lampas_shader::stageio::msl(source, &function.name, &options)
            .ok()
            .flatten()?
    } else {
        lampas_shader::stageio::metallib(&library.data, &function.name)
            .ok()
            .flatten()?
    };
    Some(crate::view::GeometryStageView::of(
        stage,
        Some(function.name.clone()),
        io,
    ))
}

fn geometry_stages(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Vec<crate::view::GeometryStageView> {
    let Ok((state, _)) = metal_state(capture, frame, event) else {
        return Vec::new();
    };
    let Some(pipeline_id) = state.render_pipeline else {
        return Vec::new();
    };
    let Some(pipeline) = capture.render_pipelines.get(&pipeline_id) else {
        return Vec::new();
    };
    let mut stages = Vec::new();
    match pipeline {
        md::RenderPipelineDesc::Vertex(desc) => {
            if let Some(view) = function_stage_io(
                capture,
                desc.vertex_function,
                lampas_shader::reflect::ShaderStage::Vertex,
            ) {
                stages.push(view);
            }
        }
        md::RenderPipelineDesc::Mesh(desc) => {
            if let Some(object) = desc.object_function
                && let Some(view) =
                    function_stage_io(capture, object, lampas_shader::reflect::ShaderStage::Object)
            {
                stages.push(view);
            }
            if let Some(mesh) = desc.mesh_function
                && let Some(view) =
                    function_stage_io(capture, mesh, lampas_shader::reflect::ShaderStage::Mesh)
            {
                stages.push(view);
            }
        }
        md::RenderPipelineDesc::Tile(_) => {}
    }
    stages
}

pub fn interface_stages(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Vec<crate::view::GeometryStageView> {
    let Ok((state, _)) = metal_state(capture, frame, event) else {
        return Vec::new();
    };
    let Some(pipeline_id) = state.render_pipeline else {
        return Vec::new();
    };
    let Some(pipeline) = capture.render_pipelines.get(&pipeline_id) else {
        return Vec::new();
    };
    let mut stages = Vec::new();
    let fragment = match pipeline {
        md::RenderPipelineDesc::Vertex(desc) => desc.fragment_function,
        md::RenderPipelineDesc::Mesh(desc) => desc.fragment_function,
        md::RenderPipelineDesc::Tile(_) => None,
    };
    if let md::RenderPipelineDesc::Vertex(desc) = pipeline
        && let Some(view) = function_stage_io(
            capture,
            desc.vertex_function,
            lampas_shader::reflect::ShaderStage::Vertex,
        )
    {
        stages.push(view);
    }
    if let md::RenderPipelineDesc::Mesh(desc) = pipeline {
        if let Some(object) = desc.object_function
            && let Some(view) =
                function_stage_io(capture, object, lampas_shader::reflect::ShaderStage::Object)
        {
            stages.push(view);
        }
        if let Some(mesh) = desc.mesh_function
            && let Some(view) =
                function_stage_io(capture, mesh, lampas_shader::reflect::ShaderStage::Mesh)
        {
            stages.push(view);
        }
    }
    if let Some(fragment) = fragment
        && let Some(view) = function_stage_io(
            capture,
            fragment,
            lampas_shader::reflect::ShaderStage::Fragment,
        )
    {
        stages.push(view);
    }
    stages
}

fn export_tess_obj_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    instance: u32,
    out: &std::path::Path,
    force: bool,
    stage: crate::geometry::ExportStage,
) -> Result<(String, crate::view::GeometryExportView), Error> {
    use std::fmt::Write as _;
    let cage = stage == crate::geometry::ExportStage::TessellationControl;
    let stage_name = match stage {
        crate::geometry::ExportStage::Vertex => "vertex",
        crate::geometry::ExportStage::TessellationControl => "tessellation-control",
        _ => "tessellation-evaluation",
    };
    let extraction = lampas_metal::tess_capture(capture, frame, event)
        .map_err(|error| metal_error(format!("tessellation capture: {error}")))?;
    let output = &extraction.plan.output;
    let record_count;
    let export = if cage {
        if instance != 0 {
            return Err(metal_error(
                "Metal tessellation control cage export captures only instance 0",
            ));
        }
        let cage_output = output.cage.as_ref().ok_or_else(|| {
            metal_error(
                "the post-tessellation vertex shader exposes no patch control point data to export",
            )
        })?;
        let records = lampas_shader::msltess::decode_tess_cage_records(output, &extraction.bytes);
        if records.is_empty() {
            return Err(metal_error(format!(
                "Metal tessellation capture of event {event} produced no control point records"
            )));
        }
        record_count = records.len();
        lampas_frame::tessgeom::metal_cage_mesh(output, cage_output, &records)
            .map_err(|error| metal_error(format!("control cage export: {error}")))?
    } else {
        let absolute_instance = extraction.plan.base_instance.saturating_add(instance);
        let records: Vec<lampas_shader::msltess::TessRecord> =
            lampas_shader::msltess::decode_tess_records(output, &extraction.bytes)
                .into_iter()
                .filter(|record| record.instance == absolute_instance)
                .collect();
        if records.is_empty() {
            return Err(metal_error(format!(
                "Metal tessellation capture of event {event} produced no vertex records for instance {instance}"
            )));
        }
        record_count = records.len();
        lampas_frame::tessgeom::metal_post_tess_mesh(output, &records)
            .map_err(|error| metal_error(format!("tessellation export: {error}")))?
    };
    let text_obj = export.write_obj();
    crate::adapter::io::write_file(out, text_obj.as_bytes(), force)?;
    let bytes = text_obj.len() as u64;
    let mut text = String::new();
    let mode = if cage { " cage" } else { "" };
    let _ = writeln!(
        text,
        "wrote {} {} obj{mode} vertices={} primitives={} records={}",
        out.display(),
        crate::adapter::format::bytes(bytes),
        export.position.len(),
        export.primitive.len(),
        record_count
    );
    Ok((
        text,
        crate::view::GeometryExportView {
            path: out.display().to_string(),
            bytes,
            vertices: export.position.len(),
            primitives: export.primitive.len(),
            mode: cage.then(|| "cage".to_owned()),
            stage: Some(stage_name.to_owned()),
            instance: Some(instance),
            records: Some(record_count),
            ..Default::default()
        },
    ))
}

fn metal_stage_missing(event: u32, stage: lampas_shader::reflect::ShaderStage) -> Error {
    metal_error(format!(
        "event {event} has no {} shader stage",
        stage.name()
    ))
}

fn export_obj_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    instance: u32,
    out: &std::path::Path,
    force: bool,
    cage: bool,
    stage: crate::geometry::ExportStage,
) -> Result<(String, crate::view::GeometryExportView), Error> {
    use std::fmt::Write as _;
    let effective_stage = if cage {
        crate::geometry::ExportStage::TessellationControl
    } else {
        stage
    };
    let requested = effective_stage.shader_stage();
    if requested == Some(lampas_shader::reflect::ShaderStage::Geometry) {
        return Err(metal_stage_missing(
            event,
            lampas_shader::reflect::ShaderStage::Geometry,
        ));
    }
    if tessellation_event(capture, frame, event) {
        if let Some(requested) = requested
            && !matches!(
                requested,
                lampas_shader::reflect::ShaderStage::Vertex
                    | lampas_shader::reflect::ShaderStage::TessellationControl
                    | lampas_shader::reflect::ShaderStage::TessellationEvaluation
            )
        {
            return Err(metal_stage_missing(event, requested));
        }
        return export_tess_obj_text(capture, frame, event, instance, out, force, effective_stage);
    }
    if cage {
        return Err(metal_error(
            "control cage export requires a tessellation patch draw",
        ));
    }
    if let Some(
        requested @ (lampas_shader::reflect::ShaderStage::TessellationControl
        | lampas_shader::reflect::ShaderStage::TessellationEvaluation),
    ) = requested
    {
        return Err(metal_stage_missing(event, requested));
    }
    if meshstage_event(capture, frame, event) {
        if let Some(requested) = requested
            && requested != lampas_shader::reflect::ShaderStage::Mesh
        {
            return Err(metal_stage_missing(event, requested));
        }
        return crate::adapter::metal::meshgeom::meshstage_export_text(
            capture, frame, event, out, force,
        );
    }
    if let Some(requested) = requested
        && requested != lampas_shader::reflect::ShaderStage::Vertex
    {
        return Err(metal_stage_missing(event, requested));
    }
    let extraction = lampas_metal::mesh_capture(capture, frame, event)
        .map_err(|error| metal_error(format!("mesh capture: {error}")))?;
    let plan = &extraction.plan;
    let topology = export_topology(plan.primitive_type)
        .map_err(|error| metal_error(format!("mesh export topology: {error}")))?;
    let draw = lampas_frame::vsgeom::VsDraw {
        sub: 0,
        indexed: plan.indexed,
        vertex_count: plan.vertex_count,
        index_count: plan.vertex_count,
        instance_count: plan.instance_count,
        first_vertex: plan.first_vertex,
        first_index: 0,
        vertex_offset: plan.base_vertex,
        first_instance: plan.instance_base,
        index: plan.index.clone(),
    };
    let mapping = lampas_shader::vsout::VertexMapping {
        span: plan.span,
        vertex_base: plan.vertex_base,
        instance_base: plan.instance_base,
    };
    let export = lampas_frame::vsgeom::decode_export_mesh(
        &plan.instrumented.output,
        &extraction.bytes,
        &mapping,
        topology,
        false,
        &[draw],
        instance,
        0,
    )
    .map_err(|error| metal_error(format!("mesh export: {error}")))?;
    let text_obj = export.write_obj();
    crate::adapter::io::write_file(out, text_obj.as_bytes(), force)?;
    let bytes = text_obj.len() as u64;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "wrote {} {} obj vertices={} primitives={} instances={}",
        out.display(),
        crate::adapter::format::bytes(bytes),
        export.position.len(),
        export.primitive.len(),
        plan.instance_count
    );
    Ok((
        text,
        crate::view::GeometryExportView {
            path: out.display().to_string(),
            bytes,
            vertices: export.position.len(),
            primitives: export.primitive.len(),
            stage: Some("vertex".to_owned()),
            instance: Some(instance),
            instances: Some(plan.instance_count),
            ..Default::default()
        },
    ))
}

#[allow(clippy::too_many_arguments)]
fn geometry_output(
    capture: &Capture,
    frame: u32,
    event: u32,
    instance: u32,
    sub: Option<u32>,
    first: u32,
    count: Option<u32>,
    out: Option<&std::path::Path>,
    stage: crate::geometry::ExportStage,
    cage: bool,
    force: bool,
    validate: bool,
    json: bool,
) -> Result<String, Error> {
    if cage && out.is_none() {
        return Err(metal_error(
            "control cage inspection requires --out; pass an OBJ export destination",
        ));
    }
    let stages = geometry_stages(capture, frame, event);
    if let Some(out) = out {
        let (text, export) =
            export_obj_text(capture, frame, event, instance, out, force, cage, stage)?;
        if json {
            let view = crate::view::GeometryView::export(event, export).with_stages(stages);
            return Ok(crate::serde_support::json(&view)?);
        }
        return Ok(format!(
            "{text}{}",
            crate::adapter::query_report::geometry_stages_text(&stages)
        ));
    }
    if tessellation_event(capture, frame, event) {
        use std::fmt::Write as _;
        let extraction = lampas_metal::tess_capture(capture, frame, event)
            .map_err(|error| metal_error(format!("tessellation capture: {error}")))?;
        let output = &extraction.plan.output;
        let records = lampas_shader::msltess::decode_tess_records(output, &extraction.bytes);
        let patches: std::collections::BTreeSet<u32> =
            records.iter().map(|record| record.patch).collect();
        let vertex_output = lampas_shader::vsout::VertexOutput {
            stride: output.stride,
            slot: output.slot.clone(),
            spec_id: 0,
        };
        let vertex_columns = lampas_frame::vsgeom::columns_of(&vertex_output);
        let mut text = format!(
            "event {event} patches={} records={} columns={}\n",
            patches.len(),
            records.len(),
            output.slot.len()
        );
        for column in &vertex_columns {
            let _ = writeln!(
                text,
                "column name={} builtin={} components={}",
                crate::adapter::format::quote(&column.name),
                column.built_in.clone().unwrap_or_else(|| "-".to_owned()),
                column.components
            );
        }
        text.push_str(&crate::adapter::query_report::geometry_stages_text(&stages));
        if json {
            let columns = vertex_columns
                .iter()
                .map(crate::view::GeometryColumnView::from_vertex)
                .collect();
            let view = crate::view::GeometryView::tessellation(
                event,
                patches.len(),
                records.len(),
                columns,
            )
            .with_stages(stages);
            return Ok(crate::serde_support::json(&view)?);
        }
        return Ok(text);
    }
    if meshstage_event(capture, frame, event) {
        let (mut text, view) =
            crate::adapter::metal::meshgeom::meshstage_meshlets_report(capture, frame, event)?;
        text.push_str(&crate::adapter::query_report::geometry_stages_text(&stages));
        let view = view.with_stages(stages);
        if json {
            return Ok(crate::serde_support::json(&view)?);
        }
        return Ok(text);
    }
    let input = geometry_input(capture, frame, event)?;
    let contents = geometry_contents(capture, frame, &input, event)?;
    let selection = crate::geometry::Selection {
        instance,
        sub: sub.unwrap_or(0),
        first,
        count,
    };
    let (mut text, mut view) = match sub {
        Some(_) => {
            let geometry = input.decode(&contents, selection)?;
            (
                crate::adapter::query_report::geometry_text(&geometry),
                crate::view::GeometryView::draw(&geometry),
            )
        }
        None if input.draws.len() == 1 => {
            let geometry = input.decode(&contents, selection)?;
            (
                crate::adapter::query_report::geometry_text(&geometry),
                crate::view::GeometryView::draw(&geometry),
            )
        }
        None => {
            let list = input.draw_list();
            let mut text = crate::adapter::query_report::geometry_draws_text(&list);
            let mut geometries = Vec::new();
            if let Some(count) = count {
                for sub in 0..input.draws.len() as u32 {
                    let geometry = input.decode(
                        &contents,
                        crate::geometry::Selection {
                            instance,
                            sub,
                            first,
                            count: Some(count),
                        },
                    )?;
                    text.push_str(&crate::adapter::query_report::geometry_text(&geometry));
                    geometries.push((&geometry).into());
                }
            }
            (
                text,
                crate::view::GeometryView::draw_list(&list, geometries),
            )
        }
    };
    text.push_str(&crate::adapter::query_report::geometry_stages_text(&stages));
    view = view.with_stages(stages);
    let mut metal_validation = None;
    if validate {
        let output = lampas_metal::replay(
            capture,
            frame,
            &lampas_metal::ReplayOptions {
                compare: false,
                validate: true,
                boundary: None,
                target: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        if let Some(validation) = output.comparison.validation {
            use std::fmt::Write as _;
            let _ = writeln!(text, "validation errors {}", validation.errors);
            for message in &validation.messages {
                let _ = writeln!(text, "validation {message}");
            }
            metal_validation = Some(validation);
        }
    }
    if json {
        let view = view.with_validation(metal_validation.as_ref().map(|validation| {
            crate::view::ValidationView {
                errors: validation.errors,
                messages: validation.messages.clone(),
            }
        }));
        let output = crate::serde_support::json(&view)?;
        if let Some(validation) = &metal_validation
            && validation.errors > 0
        {
            return Err(Error::MetalValidation {
                count: validation.errors,
                messages: validation.messages.join("\n"),
            });
        }
        return Ok(output);
    }
    if let Some(validation) = &metal_validation
        && validation.errors > 0
    {
        return Err(Error::MetalValidation {
            count: validation.errors,
            messages: validation.messages.join("\n"),
        });
    }
    Ok(text)
}

#[allow(clippy::too_many_arguments)]
pub fn geometry_json(
    capture: &Capture,
    frame: u32,
    event: u32,
    instance: u32,
    sub: Option<u32>,
    first: u32,
    count: Option<u32>,
    out: Option<&std::path::Path>,
    stage: crate::geometry::ExportStage,
    cage: bool,
    force: bool,
    validate: bool,
) -> Result<String, Error> {
    geometry_output(
        capture, frame, event, instance, sub, first, count, out, stage, cage, force, validate, true,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn geometry_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    instance: u32,
    sub: Option<u32>,
    first: u32,
    count: Option<u32>,
    out: Option<&std::path::Path>,
    stage: crate::geometry::ExportStage,
    cage: bool,
    force: bool,
    validate: bool,
) -> Result<String, Error> {
    geometry_output(
        capture, frame, event, instance, sub, first, count, out, stage, cage, force, validate,
        false,
    )
}

pub fn geometry_issues(capture: &Capture, frame: u32) -> Result<Vec<GeometryIssue>, Error> {
    let query = query_frame(capture, frame);
    let mut issues = Vec::new();
    for event in &query.events {
        if !matches!(event.kind, EventKind::Draw | EventKind::ExecuteIndirect) {
            continue;
        }
        if meshstage_event(capture, frame, event.id) {
            if let Ok(analysis) =
                crate::adapter::metal::meshgeom::meshstage_analysis(capture, frame, event.id)
            {
                issues.extend(mesh_issues(event.id, &event.label, &analysis));
            }
            continue;
        }
        if tessellation_event(capture, frame, event.id) {
            continue;
        }
        let Ok(input) = geometry_input(capture, frame, event.id) else {
            continue;
        };
        let Ok(contents) = geometry_contents(capture, frame, &input, event.id) else {
            continue;
        };
        if let Some(issue) = empty_draw(event.id, &event.label, &input.draws) {
            issues.push(issue);
        }
        for sub in 0..input.draws.len() as u32 {
            let Ok(geometry) = input.decode(
                &contents,
                crate::geometry::Selection {
                    instance: 0,
                    sub,
                    first: 0,
                    count: None,
                },
            ) else {
                continue;
            };
            let label = if input.draws.len() > 1 {
                format!("{} sub {sub}", event.label)
            } else {
                event.label.clone()
            };
            issues.extend(analysis_issues(event.id, &label, &geometry.analysis));
        }
    }
    Ok(issues)
}

fn geometry_contents(
    capture: &Capture,
    frame: u32,
    input: &crate::geometry::Input,
    event: u32,
) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
    let buffers = input.ranges();
    let query = query_frame(capture, frame);
    let written: BTreeSet<ObjectId> = query
        .events
        .iter()
        .filter(|candidate| candidate.id < event)
        .flat_map(|candidate| candidate.accesses.iter())
        .filter(|access| access.access.is_write())
        .map(|access| access.resource)
        .collect();
    let mut contents = BTreeMap::new();
    for buffer in buffers {
        let data = if written.contains(&buffer) {
            if event <= 1 {
                return Err(metal_error(format!(
                    "buffer {} is written before event {event}, so geometry cannot read its value",
                    buffer.raw()
                )));
            }
            lampas_metal::event_content(capture, frame, event - 1, buffer, false).map_err(
                |error| {
                    metal_error(format!(
                        "buffer {} before event {event} replay failed: {error}",
                        buffer.raw()
                    ))
                },
            )?
        } else {
            capture
                .content(frame, buffer, ContentStage::Start)
                .ok_or(Error::GeometryQuery(
                    crate::geometry::Error::MissingBufferContent { buffer },
                ))?
                .to_vec()
        };
        contents.insert(buffer, data);
    }
    Ok(contents)
}

pub(super) fn mtl_vertex_format(code: u32) -> Option<PixelFormat> {
    match code {
        1 => Some(PixelFormat::R8G8Uint),
        2 => Some(PixelFormat::R8G8B8Uint),
        3 => Some(PixelFormat::R8G8B8A8Uint),
        4 => Some(PixelFormat::R8G8Sint),
        5 => Some(PixelFormat::R8G8B8Sint),
        6 => Some(PixelFormat::R8G8B8A8Sint),
        7 => Some(PixelFormat::R8G8Unorm),
        8 => Some(PixelFormat::R8G8B8Unorm),
        9 => Some(PixelFormat::R8G8B8A8Unorm),
        10 => Some(PixelFormat::R8G8Snorm),
        11 => Some(PixelFormat::R8G8B8Snorm),
        12 => Some(PixelFormat::R8G8B8A8Snorm),
        13 => Some(PixelFormat::R16G16Uint),
        14 => Some(PixelFormat::R16G16B16Uint),
        15 => Some(PixelFormat::R16G16B16A16Uint),
        16 => Some(PixelFormat::R16G16Sint),
        17 => Some(PixelFormat::R16G16B16Sint),
        18 => Some(PixelFormat::R16G16B16A16Sint),
        19 => Some(PixelFormat::R16G16Unorm),
        20 => Some(PixelFormat::R16G16B16Unorm),
        21 => Some(PixelFormat::R16G16B16A16Unorm),
        22 => Some(PixelFormat::R16G16Snorm),
        23 => Some(PixelFormat::R16G16B16Snorm),
        24 => Some(PixelFormat::R16G16B16A16Snorm),
        25 => Some(PixelFormat::R16G16Sfloat),
        26 => Some(PixelFormat::R16G16B16Sfloat),
        27 => Some(PixelFormat::R16G16B16A16Sfloat),
        28 => Some(PixelFormat::R32G32Sfloat),
        29 => Some(PixelFormat::R32G32B32Sfloat),
        30 => Some(PixelFormat::R32G32B32A32Sfloat),
        31 => Some(PixelFormat::R32G32Sint),
        32 => Some(PixelFormat::R32G32B32Sint),
        33 => Some(PixelFormat::R32G32B32A32Sint),
        34 => Some(PixelFormat::R32G32Uint),
        35 => Some(PixelFormat::R32G32B32Uint),
        36 => Some(PixelFormat::R32G32B32A32Uint),
        37 => Some(PixelFormat::A2B10G10R10SnormPack32),
        38 => Some(PixelFormat::A2B10G10R10UnormPack32),
        39 => Some(PixelFormat::B8G8R8A8Unorm),
        40 => Some(PixelFormat::R8Uint),
        41 => Some(PixelFormat::R8Sint),
        42 => Some(PixelFormat::R8Unorm),
        43 => Some(PixelFormat::R8Snorm),
        44 => Some(PixelFormat::R16Uint),
        45 => Some(PixelFormat::R16Sint),
        46 => Some(PixelFormat::R16Unorm),
        47 => Some(PixelFormat::R16Snorm),
        48 => Some(PixelFormat::R16Sfloat),
        49 => Some(PixelFormat::R32Sfloat),
        50 => Some(PixelFormat::R32Uint),
        51 => Some(PixelFormat::R32Sint),
        _ => None,
    }
}

fn buffer_start(
    capture: &Capture,
    frame: u32,
    buffer: ObjectId,
    event: u32,
) -> Result<&[u8], Error> {
    let query = query_frame(capture, frame);
    if query.events.iter().any(|candidate| {
        candidate.id < event
            && candidate
                .accesses
                .iter()
                .any(|access| access.resource == buffer && access.access.is_write())
    }) {
        return Err(metal_error(format!(
            "buffer {} is written before event {event}, so geometry cannot read its value without a replay boundary",
            buffer.raw()
        )));
    }
    capture
        .content(frame, buffer, ContentStage::Start)
        .ok_or(Error::GeometryQuery(
            crate::geometry::Error::MissingBufferContent { buffer },
        ))
}

fn read_words(
    data: &[u8],
    offset: u64,
    count: usize,
    buffer: ObjectId,
    event: u32,
) -> Result<Vec<u32>, Error> {
    let start = usize::try_from(offset)
        .map_err(|_| metal_error(format!("Metal indirect draw {event} offset overflow")))?;
    let end = start
        .checked_add(count * 4)
        .ok_or_else(|| metal_error(format!("Metal indirect draw {event} offset overflow")))?;
    if end > data.len() {
        return Err(metal_error(format!(
            "Metal indirect draw {event} reads past the {}-byte buffer {}",
            data.len(),
            buffer.raw()
        )));
    }
    Ok((0..count)
        .map(|index| {
            let at = start + index * 4;
            u32::from_le_bytes(data[at..at + 4].try_into().expect("four bytes"))
        })
        .collect())
}

fn geometry_input(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Result<crate::geometry::Input, Error> {
    let (state, command) = metal_state(capture, frame, event)?;
    let mut pipeline_id = state.render_pipeline;
    let mut vertex_buffers = state.vertex_buffers.clone();
    enum PendingDraw {
        Direct(md::DrawArguments),
        DirectIndexed(md::DrawIndexedArguments),
        Indirect {
            indirect_buffer: ObjectId,
            offset: u64,
        },
        IndirectIndexed {
            index_type: u32,
            index_buffer: Option<ObjectId>,
            index_buffer_offset: u64,
            indirect_buffer: ObjectId,
            offset: u64,
        },
        Execute {
            buffer: ObjectId,
            range: md::IndirectRange,
        },
    }
    let pending = vec![match command {
        md::Command::DrawPrimitives(draw) => PendingDraw::Direct(*draw),
        md::Command::DrawIndexedPrimitives(draw) => PendingDraw::DirectIndexed(*draw),
        md::Command::DrawPrimitivesIndirect {
            indirect_buffer,
            indirect_buffer_offset,
            ..
        } => PendingDraw::Indirect {
            indirect_buffer: *indirect_buffer,
            offset: *indirect_buffer_offset,
        },
        md::Command::DrawIndexedPrimitivesIndirect {
            index_type,
            index_buffer,
            index_buffer_offset,
            indirect_buffer,
            indirect_buffer_offset,
            ..
        } => PendingDraw::IndirectIndexed {
            index_type: *index_type,
            index_buffer: *index_buffer,
            index_buffer_offset: *index_buffer_offset,
            indirect_buffer: *indirect_buffer,
            offset: *indirect_buffer_offset,
        },
        md::Command::ExecuteIndirect { buffer, range } => PendingDraw::Execute {
            buffer: *buffer,
            range: *range,
        },
        _ => return Err(metal_error(format!("event {event} is not a draw"))),
    }];
    let mut indexed = false;
    let mut indirect = false;
    let mut draws = Vec::new();
    let mut index_resource: Option<ObjectId> = None;
    let mut index_offset = 0u64;
    let mut index_format: Option<u32> = None;
    let mut defer_index = |resource: Option<ObjectId>,
                           offset: u64,
                           format: u32,
                           event: u32|
     -> Result<(), Error> {
        let resource = resource.ok_or(Error::GeometryQuery(
            crate::geometry::Error::MissingIndexBuffer { event },
        ))?;
        match (index_resource, index_format) {
            (None, _) => {
                index_resource = Some(resource);
                index_offset = offset;
                index_format = Some(format);
                Ok(())
            }
            (Some(existing), Some(existing_format))
                if existing == resource && existing_format == format =>
            {
                if index_offset != offset {
                    return Err(metal_error(format!(
                        "Metal indexed draws use different index buffer offsets in event {event}"
                    )));
                }
                Ok(())
            }
            _ => Err(metal_error(format!(
                "Metal indirect draws rebind index buffers within event {event}"
            ))),
        }
    };
    for item in pending {
        match item {
            PendingDraw::Direct(draw) => {
                draws.push(DrawParameters::direct(
                    draw.vertex_count,
                    0,
                    draw.instance_count,
                    draw.vertex_start,
                    0,
                    0,
                    draw.base_instance,
                ));
            }
            PendingDraw::DirectIndexed(draw) => {
                indexed = true;
                defer_index(
                    draw.index_buffer,
                    draw.index_buffer_offset,
                    draw.index_type,
                    event,
                )?;
                draws.push(DrawParameters::direct(
                    0,
                    draw.index_count,
                    draw.instance_count,
                    0,
                    0,
                    draw.base_vertex,
                    draw.base_instance,
                ));
            }
            PendingDraw::Indirect {
                indirect_buffer,
                offset,
                ..
            } => {
                let data = buffer_start(capture, frame, indirect_buffer, event)?;
                let words = read_words(data, offset, 4, indirect_buffer, event)?;
                indirect = true;
                draws.push(DrawParameters::direct(
                    words[0], 0, words[1], words[2], 0, 0, words[3],
                ));
            }
            PendingDraw::IndirectIndexed {
                index_type,
                index_buffer,
                index_buffer_offset,
                indirect_buffer,
                offset,
                ..
            } => {
                let data = buffer_start(capture, frame, indirect_buffer, event)?;
                indexed = true;
                defer_index(index_buffer, index_buffer_offset, index_type, event)?;
                let words = read_words(data, offset, 5, indirect_buffer, event)?;
                indirect = true;
                draws.push(DrawParameters::direct(
                    0,
                    words[0],
                    words[1],
                    0,
                    words[2],
                    words[3] as i32,
                    words[4],
                ));
            }
            PendingDraw::Execute { buffer, range } => {
                indirect = true;
                let slots = capture
                    .frames
                    .get(&frame)
                    .and_then(|entry| entry.indirect_commands.get(&buffer))
                    .ok_or_else(|| {
                        metal_error(format!(
                            "Metal indirect command buffer {} has no captured commands",
                            buffer.raw()
                        ))
                    })?;
                let (start, end) = match range {
                    md::IndirectRange::Range { location, length } => {
                        let start = location as usize;
                        let end = start.saturating_add(length as usize);
                        if end > slots.len() {
                            return Err(metal_error(format!(
                                "Metal indirect command range {start}+{length} exceeds {} captured commands",
                                slots.len()
                            )));
                        }
                        (start, end)
                    }
                    md::IndirectRange::Buffer {
                        buffer: range_buffer,
                        offset,
                    } => {
                        let data = buffer_start(capture, frame, range_buffer, event)?;
                        let words = read_words(data, offset, 2, range_buffer, event)?;
                        let start = words[0] as usize;
                        let end = start.saturating_add(words[1] as usize);
                        if end > slots.len() {
                            return Err(metal_error(format!(
                                "Metal indirect command range buffer selects {start}..{end}, beyond {} captured commands",
                                slots.len()
                            )));
                        }
                        (start, end)
                    }
                };
                for slot in slots.iter().take(end).skip(start) {
                    let mut local_pipeline = pipeline_id;
                    let mut local_buffers = vertex_buffers.clone();
                    for inner in slot {
                        match inner {
                            md::IndirectCommand::Render(
                                md::IndirectRenderCommand::SetRenderPipelineState(value),
                            ) => local_pipeline = *value,
                            md::IndirectCommand::Render(
                                md::IndirectRenderCommand::SetVertexBuffer {
                                    index,
                                    resource,
                                    offset,
                                },
                            )
                            | md::IndirectCommand::Render(
                                md::IndirectRenderCommand::SetVertexBufferStride {
                                    index,
                                    resource,
                                    offset,
                                    ..
                                },
                            ) => {
                                local_buffers.insert(*index, (*resource, *offset));
                            }
                            md::IndirectCommand::Render(
                                md::IndirectRenderCommand::DrawPrimitives(draw),
                            ) => {
                                if pipeline_id.is_none() {
                                    pipeline_id = local_pipeline;
                                    vertex_buffers = local_buffers.clone();
                                } else if local_pipeline != pipeline_id {
                                    return Err(metal_error(
                                        "Metal indirect draws switch render pipelines within one event"
                                            .to_owned(),
                                    ));
                                }
                                draws.push(DrawParameters::direct(
                                    draw.vertex_count,
                                    0,
                                    draw.instance_count,
                                    draw.vertex_start,
                                    0,
                                    0,
                                    draw.base_instance,
                                ));
                            }
                            md::IndirectCommand::Render(
                                md::IndirectRenderCommand::DrawIndexedPrimitives(draw),
                            ) => {
                                if pipeline_id.is_none() {
                                    pipeline_id = local_pipeline;
                                    vertex_buffers = local_buffers.clone();
                                } else if local_pipeline != pipeline_id {
                                    return Err(metal_error(
                                        "Metal indirect draws switch render pipelines within one event"
                                            .to_owned(),
                                    ));
                                }
                                indexed = true;
                                defer_index(
                                    draw.index_buffer,
                                    draw.index_buffer_offset,
                                    draw.index_type,
                                    event,
                                )?;
                                draws.push(DrawParameters::direct(
                                    0,
                                    draw.index_count,
                                    draw.instance_count,
                                    0,
                                    0,
                                    draw.base_vertex,
                                    draw.base_instance,
                                ));
                            }
                            md::IndirectCommand::Render(_) => {}
                            md::IndirectCommand::Compute(_) => {
                                return Err(metal_error(
                                    "Metal compute indirect commands are not draws".to_owned(),
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    let pipeline_id =
        pipeline_id.ok_or_else(|| metal_error(format!("event {event} has no render pipeline")))?;
    let Some(pipeline) = capture.render_pipelines.get(&pipeline_id) else {
        return Err(metal_error(format!(
            "Metal render pipeline {} is missing",
            pipeline_id.raw()
        )));
    };
    let (descriptor, topology) = match pipeline {
        md::RenderPipelineDesc::Vertex(pipeline) => (
            pipeline.vertex_descriptor.as_ref(),
            crate::geometry::Topology::from_metal(pipeline.input_primitive_topology),
        ),
        md::RenderPipelineDesc::Mesh(_) | md::RenderPipelineDesc::Tile(_) => {
            return Err(metal_error(format!(
                "Metal render pipeline {} is not a vertex pipeline",
                pipeline_id.raw()
            )));
        }
    };
    let mut attributes = Vec::new();
    if let Some(descriptor) = descriptor {
        for (location, attribute) in descriptor.attributes.iter().enumerate() {
            let Some(attribute) = attribute else {
                continue;
            };
            let format = mtl_vertex_format(attribute.format).ok_or_else(|| {
                metal_error(format!(
                    "vertex attribute {location} uses Metal format {}, which geometry cannot decode",
                    attribute.format
                ))
            })?;
            attributes.push(crate::geometry::Attribute {
                location: location as u32,
                binding: attribute.buffer_index,
                offset: attribute.offset,
                format,
            });
        }
    }
    let mut bindings = Vec::new();
    for (slot, (resource, offset)) in &vertex_buffers {
        let Some(resource) = resource else {
            continue;
        };
        let layout = descriptor
            .and_then(|descriptor| descriptor.layouts.get(*slot as usize))
            .copied()
            .unwrap_or(md::VertexBufferLayoutDesc::DEFAULT);
        bindings.push(crate::geometry::Binding {
            binding: *slot,
            buffer: *resource,
            offset: *offset,
            stride: layout.stride,
            per_instance: layout.step_function == 2,
            divisor: u32::try_from(layout.step_rate.max(1)).unwrap_or(u32::MAX),
        });
    }
    let index = if indexed {
        let resource = index_resource.ok_or(Error::GeometryQuery(
            crate::geometry::Error::MissingIndexBuffer { event },
        ))?;
        let format = match index_format {
            Some(0) => crate::geometry::IndexFormat::U16,
            Some(1) => crate::geometry::IndexFormat::U32,
            Some(code) => {
                return Err(Error::GeometryQuery(
                    crate::geometry::Error::UnsupportedIndexType { event, bytes: code },
                ));
            }
            None => {
                return Err(Error::GeometryQuery(
                    crate::geometry::Error::MissingIndexBuffer { event },
                ));
            }
        };
        Some(crate::geometry::IndexBinding {
            buffer: resource,
            offset: index_offset,
            format,
        })
    } else {
        None
    };
    Ok(crate::geometry::Input {
        event,
        label: crate::adapter::metal::command_description(command),
        indexed,
        indirect,
        draws,
        attributes,
        bindings,
        index,
        restart: None,
        topology,
        draw_states: BTreeMap::new(),
    })
}

fn function_labels(capture: &Capture, ids: &[ObjectId]) -> String {
    if ids.is_empty() {
        return "none".to_owned();
    }
    ids.iter()
        .map(|id| function_label(capture, *id))
        .collect::<Vec<_>>()
        .join(",")
}

fn linked_set_label(capture: &Capture, set: &md::LinkedFunctionSet) -> String {
    let mut parts = Vec::new();
    if !set.functions.is_empty() {
        parts.push(format!(
            "functions={}",
            function_labels(capture, &set.functions)
        ));
    }
    if !set.binary_functions.is_empty() {
        parts.push(format!(
            "binary={}",
            function_labels(capture, &set.binary_functions)
        ));
    }
    if !set.private_functions.is_empty() {
        parts.push(format!(
            "private={}",
            function_labels(capture, &set.private_functions)
        ));
    }
    if !set.groups.is_empty() {
        let groups = set
            .groups
            .iter()
            .map(|group| {
                format!(
                    "{}={}",
                    group.name,
                    function_labels(capture, &group.functions)
                )
            })
            .collect::<Vec<_>>()
            .join(";");
        parts.push(format!("groups={groups}"));
    }
    parts.join("|")
}

fn append_linking_fields(
    capture: &Capture,
    linking: &md::PipelineLinkingDesc,
    fields: &mut Vec<(String, String)>,
) {
    match linking {
        md::PipelineLinkingDesc::LinkedRender {
            vertex,
            fragment,
            tile,
            object,
            mesh,
            support_adding_vertex_binary_functions,
            support_adding_fragment_binary_functions,
            support_adding_binary_functions,
            max_call_stack_depth,
            preloaded_libraries,
        } => {
            for (name, set) in [
                ("vertexLinked", vertex),
                ("fragmentLinked", fragment),
                ("tileLinked", tile),
                ("objectLinked", object),
                ("meshLinked", mesh),
            ] {
                if let Some(set) = set {
                    fields.push((name.to_owned(), linked_set_label(capture, set)));
                }
            }
            if *support_adding_vertex_binary_functions {
                fields.push((
                    "supportAddingVertexBinaryFunctions".to_owned(),
                    "true".to_owned(),
                ));
            }
            if *support_adding_fragment_binary_functions {
                fields.push((
                    "supportAddingFragmentBinaryFunctions".to_owned(),
                    "true".to_owned(),
                ));
            }
            if *support_adding_binary_functions {
                fields.push(("supportAddingBinaryFunctions".to_owned(), "true".to_owned()));
            }
            if *max_call_stack_depth != 0 {
                fields.push((
                    "maxCallStackDepth".to_owned(),
                    max_call_stack_depth.to_string(),
                ));
            }
            if !preloaded_libraries.is_empty() {
                fields.push((
                    "preloadedLibraries".to_owned(),
                    preloaded_libraries
                        .iter()
                        .map(|id| id.raw().to_string())
                        .collect::<Vec<_>>()
                        .join(","),
                ));
            }
        }
        md::PipelineLinkingDesc::LinkedCompute {
            thread_group_size_is_multiple_of_thread_execution_width,
            max_total_threads_per_threadgroup,
            required_threads_per_threadgroup,
            support_indirect_command_buffers,
            support_adding_binary_functions,
            max_call_stack_depth,
            linked,
            preloaded_libraries,
        } => {
            fields.push((
                "threadgroupMultiple".to_owned(),
                thread_group_size_is_multiple_of_thread_execution_width.to_string(),
            ));
            fields.push((
                "maxThreads".to_owned(),
                max_total_threads_per_threadgroup.to_string(),
            ));
            if *required_threads_per_threadgroup != [0, 0, 0] {
                fields.push((
                    "requiredThreads".to_owned(),
                    format!(
                        "{}x{}x{}",
                        required_threads_per_threadgroup[0],
                        required_threads_per_threadgroup[1],
                        required_threads_per_threadgroup[2]
                    ),
                ));
            }
            fields.push((
                "supportIndirect".to_owned(),
                support_indirect_command_buffers.to_string(),
            ));
            if *support_adding_binary_functions {
                fields.push(("supportAddingBinaryFunctions".to_owned(), "true".to_owned()));
            }
            if *max_call_stack_depth != 0 {
                fields.push((
                    "maxCallStackDepth".to_owned(),
                    max_call_stack_depth.to_string(),
                ));
            }
            if let Some(linked) = linked {
                fields.push(("linked".to_owned(), linked_set_label(capture, linked)));
            }
            if !preloaded_libraries.is_empty() {
                fields.push((
                    "preloadedLibraries".to_owned(),
                    preloaded_libraries
                        .iter()
                        .map(|id| id.raw().to_string())
                        .collect::<Vec<_>>()
                        .join(","),
                ));
            }
        }
        md::PipelineLinkingDesc::BinaryCompute { base, functions } => {
            fields.push(("binaryBase".to_owned(), base.raw().to_string()));
            fields.push((
                "binaryFunctions".to_owned(),
                function_labels(capture, functions),
            ));
        }
        md::PipelineLinkingDesc::BinaryRender {
            base,
            vertex,
            fragment,
            tile,
        } => {
            fields.push(("binaryBase".to_owned(), base.raw().to_string()));
            for (name, ids) in [
                ("vertexBinary", vertex),
                ("fragmentBinary", fragment),
                ("tileBinary", tile),
            ] {
                if !ids.is_empty() {
                    fields.push((name.to_owned(), function_labels(capture, ids)));
                }
            }
        }
        _ => {}
    }
}

pub fn pipelines(capture: &Capture) -> Vec<PipelineInfo> {
    let mut pipelines = Vec::new();
    for (id, pipeline) in &capture.render_pipelines {
        let (kind, mut fields) = match pipeline {
            md::RenderPipelineDesc::Vertex(pipeline) => {
                let vertex = function_label(capture, pipeline.vertex_function);
                let fragment = pipeline
                    .fragment_function
                    .map_or_else(|| "none".to_owned(), |id| function_label(capture, id));
                let attributes = pipeline.vertex_descriptor.as_ref().map_or(0, |descriptor| {
                    descriptor.attributes.iter().filter(|a| a.is_some()).count()
                });
                let layouts = pipeline
                    .vertex_descriptor
                    .as_ref()
                    .map_or(0, |descriptor| descriptor.layouts.len());
                let blend_targets = pipeline
                    .color_attachments
                    .iter()
                    .flatten()
                    .filter(|attachment| attachment.blending_state == md::BLEND_STATE_ENABLED)
                    .count();
                let color_targets = pipeline.color_attachments.iter().flatten().count();
                let mut fields = vec![
                    ("vertex".to_owned(), vertex),
                    ("fragment".to_owned(), fragment),
                    ("samples".to_owned(), pipeline.sample_count.to_string()),
                    (
                        "topology".to_owned(),
                        pipeline.input_primitive_topology.to_string(),
                    ),
                    ("colors".to_owned(), color_targets.to_string()),
                    ("blendTargets".to_owned(), blend_targets.to_string()),
                    ("attributes".to_owned(), attributes.to_string()),
                    ("layouts".to_owned(), layouts.to_string()),
                    (
                        "alphaToCoverage".to_owned(),
                        pipeline.alpha_to_coverage_enabled.to_string(),
                    ),
                    (
                        "raster".to_owned(),
                        pipeline.rasterization_enabled.to_string(),
                    ),
                ];
                if let Some(format) = pipeline.depth_attachment_format {
                    fields.push(("depthFormat".to_owned(), format.to_string()));
                }
                if let Some(format) = pipeline.stencil_attachment_format {
                    fields.push(("stencilFormat".to_owned(), format.to_string()));
                }
                ("render", fields)
            }
            md::RenderPipelineDesc::Mesh(pipeline) => {
                let object = pipeline
                    .object_function
                    .map_or_else(|| "none".to_owned(), |id| function_label(capture, id));
                let mesh = pipeline
                    .mesh_function
                    .map_or_else(|| "none".to_owned(), |id| function_label(capture, id));
                let fragment = pipeline
                    .fragment_function
                    .map_or_else(|| "none".to_owned(), |id| function_label(capture, id));
                let color_targets = pipeline.color_attachments.iter().flatten().count();
                let blend_targets = pipeline
                    .color_attachments
                    .iter()
                    .flatten()
                    .filter(|attachment| attachment.blending_state == md::BLEND_STATE_ENABLED)
                    .count();
                let mut fields = vec![
                    ("object".to_owned(), object),
                    ("mesh".to_owned(), mesh),
                    ("fragment".to_owned(), fragment),
                    ("samples".to_owned(), pipeline.sample_count.to_string()),
                    ("colors".to_owned(), color_targets.to_string()),
                    ("blendTargets".to_owned(), blend_targets.to_string()),
                    (
                        "payload".to_owned(),
                        pipeline.payload_memory_length.to_string(),
                    ),
                    (
                        "alphaToCoverage".to_owned(),
                        pipeline.alpha_to_coverage_enabled.to_string(),
                    ),
                    (
                        "raster".to_owned(),
                        pipeline.rasterization_enabled.to_string(),
                    ),
                ];
                if let Some(format) = pipeline.depth_attachment_format {
                    fields.push(("depthFormat".to_owned(), format.to_string()));
                }
                if let Some(format) = pipeline.stencil_attachment_format {
                    fields.push(("stencilFormat".to_owned(), format.to_string()));
                }
                ("mesh", fields)
            }
            md::RenderPipelineDesc::Tile(pipeline) => {
                let tile = function_label(capture, pipeline.tile_function);
                let color_targets = pipeline.color_attachments.iter().flatten().count();
                (
                    "tile",
                    vec![
                        ("tile".to_owned(), tile),
                        ("samples".to_owned(), pipeline.sample_count.to_string()),
                        ("colors".to_owned(), color_targets.to_string()),
                        (
                            "matchesTile".to_owned(),
                            pipeline.threadgroup_size_matches_tile_size.to_string(),
                        ),
                        (
                            "maxThreads".to_owned(),
                            pipeline.max_total_threads_per_threadgroup.to_string(),
                        ),
                    ],
                )
            }
        };
        if let Some(linking) = capture.pipeline_linking.get(id) {
            append_linking_fields(capture, linking, &mut fields);
        }
        pipelines.push(PipelineInfo {
            id: *id,
            kind: kind.to_owned(),
            fields,
        });
    }
    for (id, pipeline) in &capture.compute_pipelines {
        let mut fields = vec![(
            "function".to_owned(),
            function_label(capture, pipeline.function),
        )];
        if let Some(linking) = capture.pipeline_linking.get(id) {
            append_linking_fields(capture, linking, &mut fields);
        }
        pipelines.push(PipelineInfo {
            id: *id,
            kind: "compute".to_owned(),
            fields,
        });
    }
    for (id, pipeline) in &capture.machine_learning_pipelines {
        let inputs = pipeline
            .input_dimensions
            .iter()
            .map(|input| {
                format!(
                    "{}={}",
                    input.buffer_index,
                    super::model::format_extents(&input.dimensions)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let bindings = pipeline
            .bindings
            .iter()
            .map(|binding| {
                let mut text = format!(
                    "{}:{}:{}",
                    binding.index, binding.binding_type, binding.name
                );
                if let Some(data_type) = binding.tensor_data_type {
                    text.push_str(&format!(":{}", md::tensor_data_type_name(data_type)));
                }
                if let Some(dimensions) = &binding.dimensions {
                    text.push_str(&format!(":{}", super::model::format_extents(dimensions)));
                }
                match binding.access {
                    0 => text.push_str(":read"),
                    2 => text.push_str(":write"),
                    _ => text.push_str(":readwrite"),
                }
                text
            })
            .collect::<Vec<_>>()
            .join(",");
        let mut fields = vec![
            (
                "function".to_owned(),
                function_label(capture, pipeline.function),
            ),
            (
                "heapSize".to_owned(),
                pipeline.intermediates_heap_size.to_string(),
            ),
        ];
        if !inputs.is_empty() {
            fields.push(("inputs".to_owned(), inputs));
        }
        if !bindings.is_empty() {
            fields.push(("bindings".to_owned(), bindings));
        }
        pipelines.push(PipelineInfo {
            id: *id,
            kind: "machine-learning".to_owned(),
            fields,
        });
    }
    pipelines
}

pub fn pipelines_text(capture: &Capture) -> String {
    crate::adapter::query_report::pipelines_text(&pipelines(capture))
}

pub fn shader_instrumentation_text(
    frame: u32,
    event: u32,
    report: &lampas_metal::instrumentation::InstrumentationReport,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "instrumentation frame {frame} event {event} stage {} pipeline {} shader {} blocks {} instructions {}",
        report.stage.name(),
        report.pipeline.raw(),
        report.shader.raw(),
        report.layout.blocks.len(),
        report.layout.instructions.len()
    );
    crate::adapter::query_report::shader_counters_text(&mut out, &report.layout, &report.counters);
    out
}

pub fn shader_instrumentation_view(
    frame: u32,
    event: u32,
    report: &lampas_metal::instrumentation::InstrumentationReport,
) -> crate::view::ShaderInstrumentationView {
    crate::view::ShaderInstrumentationView::new(
        frame,
        event,
        report.stage.name(),
        Some(report.pipeline.raw()),
        Some(report.shader.raw()),
        false,
        None,
        &report.layout,
        &report.counters,
    )
}

pub fn submissions(capture: &Capture, frame: u32) -> Vec<SubmissionInfo> {
    let Some(entry) = capture.frames.get(&frame) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    if !entry.commands.is_empty() {
        rows.push(SubmissionInfo {
            family: None,
            sequence: 1,
            kind: "execute".to_owned(),
            queue: "0".to_owned(),
            detail: format!("commands {}", entry.commands.len()),
        });
    }
    if let Some(texture) = entry.present {
        rows.push(SubmissionInfo {
            family: None,
            sequence: rows.len() as u64 + 1,
            kind: "present".to_owned(),
            queue: "-".to_owned(),
            detail: format!("texture {}", texture.raw()),
        });
    }
    rows
}

pub fn submissions_text(capture: &Capture, frame: u32) -> String {
    crate::adapter::query_report::submissions_text(&submissions(capture, frame))
}

fn metal_load_action(action: u32) -> String {
    match action {
        0 => "dont-care",
        1 => "load",
        2 => "clear",
        _ => "unknown",
    }
    .to_owned()
}

fn metal_store_action(action: u32) -> String {
    match action {
        0 => "dont-care",
        1 => "store",
        2 => "multisample-resolve",
        3 => "store-and-multisample-resolve",
        4 => "unknown",
        5 => "custom-sample-depth-store",
        _ => "unknown",
    }
    .to_owned()
}

fn texture_format_name(capture: &Capture, texture: ObjectId) -> Option<String> {
    let entry = capture.resources.get(&texture)?;
    let md::ResourceKind::Texture(desc) = &entry.resource.kind else {
        return None;
    };
    layout::pixel_format(desc.pixel_format).map(|format| format.name().to_owned())
}

fn metal_attachment(
    capture: &Capture,
    attachment: &md::RenderPassAttachment,
    role: &'static str,
) -> AttachmentView {
    AttachmentView::new(attachment.texture.raw(), role)
        .with_load(Some(metal_load_action(attachment.load_action)))
        .with_store(Some(metal_store_action(attachment.store_action)))
        .with_resolve(attachment.resolve_texture.map(|texture| texture.raw()))
        .with_format(texture_format_name(capture, attachment.texture))
}

fn render_chain_end(commands: &[md::Command], start: usize) -> Option<usize> {
    let mut begin = start;
    loop {
        let end = commands
            .iter()
            .enumerate()
            .skip(begin + 1)
            .find_map(|(index, command)| {
                matches!(command, md::Command::EndEncoding).then_some(index)
            })?;
        let suspends = matches!(
            commands.get(begin),
            Some(md::Command::BeginRenderPass(desc)) if desc.suspends()
        );
        if suspends
            && matches!(
                commands.get(end + 1),
                Some(md::Command::BeginRenderPass(desc)) if desc.resumes()
            )
        {
            begin = end + 1;
            continue;
        }
        return Some(end);
    }
}

pub fn events_view(
    capture: &Capture,
    frame: u32,
    filter: &crate::EventFilter,
    only_draws: bool,
    limit: Option<usize>,
) -> EventsView {
    let query = query_frame(capture, frame);
    crate::view::events_view(&query, filter, only_draws, limit)
}

pub fn frames_view(capture: &Capture) -> FramesView {
    let frames = capture
        .frame_indices()
        .into_iter()
        .map(|frame| {
            let query = query_frame(capture, frame);
            let passes = passes_view(capture, frame).passes.len();
            let submissions = submissions(capture, frame).len();
            let presents = usize::from(
                capture
                    .frames
                    .get(&frame)
                    .is_some_and(|entry| entry.present.is_some()),
            );
            FrameView::from_query(&query, passes, submissions, presents)
        })
        .collect();
    FramesView { frames }
}

pub fn passes_view(capture: &Capture, frame: u32) -> PassesView {
    let commands = capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands.as_slice())
        .unwrap_or(&[]);
    let mut passes = Vec::new();
    for (index, command) in commands.iter().enumerate() {
        let md::Command::BeginRenderPass(desc) = command else {
            continue;
        };
        let event = index as u32 + 1;
        let end_event = render_chain_end(commands, index).map(|end| end as u32 + 1);
        let mut attachments = Vec::new();
        for attachment in desc.color_attachments.iter().flatten() {
            attachments.push(metal_attachment(capture, attachment, "color"));
        }
        if let Some(attachment) = &desc.depth_attachment {
            attachments.push(metal_attachment(capture, attachment, "depth"));
        }
        if let Some(attachment) = &desc.stencil_attachment {
            attachments.push(metal_attachment(capture, attachment, "stencil"));
        }
        let mut pass = PassView::new(
            event,
            "render-pass",
            crate::adapter::metal::command_description(command),
        )
        .with_attachments(attachments);
        pass.end_event = end_event;
        passes.push(pass);
    }
    PassesView { frame, passes }
}

pub fn timing(capture: &Capture, frame: u32) -> Option<TimingInfo> {
    let entry = capture.frames.get(&frame)?;
    let mut spans = Vec::new();
    if let Some(base) = entry
        .gpu_timings
        .iter()
        .map(|timing| timing.start_nanoseconds)
        .min()
    {
        for timing in &entry.gpu_timings {
            let start_nanoseconds = timing.start_nanoseconds.saturating_sub(base) as f64;
            let nanoseconds = timing
                .end_nanoseconds
                .saturating_sub(timing.start_nanoseconds);
            spans.push(TimingSpan {
                event: timing.first_event,
                label: "command-buffer".to_owned(),
                pool: ObjectId::from_raw(0),
                depth: 0,
                begin: timing.first_event,
                end: timing.last_event,
                start_nanoseconds,
                nanoseconds: nanoseconds as f64,
            });
        }
        spans.sort_by_key(|span| (span.event, span.end));
    }
    let mut counters = Vec::new();
    let mut visibility_buffer = None;
    for (index, command) in entry.commands.iter().enumerate() {
        let event = index as u32 + 1;
        match command {
            md::Command::BeginRenderPass(desc) => {
                visibility_buffer = desc.visibility_result_buffer;
            }
            md::Command::EndEncoding => visibility_buffer = None,
            md::Command::SetVisibilityResultMode { mode, offset } if *mode != 0 => {
                let Some(buffer) = visibility_buffer else {
                    continue;
                };
                let Some(data) = capture.content(frame, buffer, lampas_model::ContentStage::End)
                else {
                    continue;
                };
                let offset = usize::try_from(*offset).ok();
                let Some(offset) = offset else {
                    continue;
                };
                let Some(bytes) = data.get(offset..offset + 8) else {
                    continue;
                };
                let value = u64::from_le_bytes(bytes.try_into().expect("eight bytes"));
                let label = match *mode {
                    1 => "visibility-boolean",
                    2 => "visibility-counting",
                    _ => "visibility",
                };
                counters.push(TimingCounter {
                    event,
                    label: label.to_owned(),
                    pool: buffer,
                    query: (offset / 8) as u32,
                    depth: 0,
                    statistics: vec![("value".to_owned(), value)],
                });
            }
            _ => {}
        }
    }
    if spans.is_empty() && counters.is_empty() {
        return None;
    }
    Some(TimingInfo {
        spans,
        counters,
        ..TimingInfo::default()
    })
}

pub fn timing_text(capture: &Capture, frame: u32) -> String {
    crate::adapter::query_report::timing_text(timing(capture, frame).as_ref())
}

fn profile_gpu(capture: &Capture, frame: u32, samples: &[ProfileSample]) -> GpuProfile {
    let samples: BTreeMap<u32, &ProfileSample> = samples
        .iter()
        .map(|sample| (sample.event, sample))
        .collect();
    let mut spans = Vec::new();
    let mut passes = Vec::new();
    if let Some(entry) = capture.frames.get(&frame) {
        for (index, command) in entry.commands.iter().enumerate() {
            let event = index as u32 + 1;
            let sample = samples.get(&event).copied();
            match lampas_model::profile::metal_command(command) {
                Some(ProfileCommand::Action(kind)) => spans.push(ProfileSpan {
                    event,
                    kind,
                    depth: passes.len() as u32,
                    pass: passes.last().copied(),
                    label: crate::adapter::metal::command_description(command),
                    nanos: sample.and_then(|sample| sample.nanos),
                    counters: sample
                        .map(|sample| sample.counters.clone())
                        .unwrap_or_default(),
                }),
                Some(ProfileCommand::PassBegin) => {
                    spans.push(ProfileSpan {
                        event,
                        kind: ProfileKind::Pass,
                        depth: passes.len() as u32,
                        pass: passes.last().copied(),
                        label: crate::adapter::metal::command_description(command),
                        nanos: sample.and_then(|sample| sample.nanos),
                        counters: sample
                            .map(|sample| sample.counters.clone())
                            .unwrap_or_default(),
                    });
                    passes.push(event);
                }
                Some(ProfileCommand::PassEnd) => {
                    passes.pop();
                }
                None => {}
            }
        }
    }
    GpuProfile::new(spans)
}

pub fn shader_debug_info(
    capture: &Capture,
    id: ObjectId,
    library: &md::Library,
) -> Option<lampas_shader::debug::ShaderDebugInfo> {
    let mut info = lampas_shader::debug::ShaderDebugInfo {
        language: Some("msl".to_owned()),
        ..Default::default()
    };
    if library.source {
        info.source = Some(String::from_utf8_lossy(&library.data).into_owned());
        return Some(info);
    }
    if library.metadata_only() {
        return None;
    }
    let parsed = lampas_shader::metallib::container::Library::parse(&library.data).ok()?;
    for function in capture
        .functions
        .iter()
        .filter(|(_, function)| function.library == id)
    {
        let Some(entry) = parsed
            .functions
            .iter()
            .find(|entry| entry.name == function.1.name)
        else {
            continue;
        };
        let Some(bitcode) = &entry.bitcode else {
            continue;
        };
        let Ok(module) = lampas_shader::metallib::air::decode(bitcode) else {
            continue;
        };
        let mut matched = false;
        for body in &module.functions {
            let global_name = module
                .globals
                .get(body.slot as usize)
                .map(|global| global.name.as_str());
            if global_name.is_some_and(|name| name != function.1.name) {
                continue;
            }
            matched = true;
            let body_info = lampas_shader::metallib::air::instruction_debug_info(body);
            info.merge(body_info);
        }
        if !matched {
            for body in &module.functions {
                info.merge(lampas_shader::metallib::air::instruction_debug_info(body));
            }
        }
    }
    Some(info)
}

pub fn shaders_view(capture: &Capture) -> crate::view::ShadersView {
    let shaders = capture
        .libraries
        .iter()
        .map(|(id, library)| {
            let functions: Vec<crate::view::ShaderFunctionView> = capture
                .functions
                .iter()
                .filter(|(_, function)| function.library == *id)
                .map(|(function_id, function)| crate::view::ShaderFunctionView {
                    id: function_id.raw(),
                    name: function.name.clone(),
                })
                .collect();
            let detail = if functions.is_empty() {
                None
            } else {
                Some(
                    functions
                        .iter()
                        .map(|function| format!("{}:{}", function.id, function.name))
                        .collect::<Vec<_>>()
                        .join(","),
                )
            };
            let stage = if library.metadata_only() {
                "metadata"
            } else if library.source {
                "source"
            } else {
                "metallib"
            };
            let view = crate::view::ShaderView {
                id: Some(id.raw()),
                owner: format!("library:{}", id.raw()),
                stage: Some(stage.to_owned()),
                bytes: library.data.len() as u64,
                detail,
                words: None,
                label: None,
                entries: Vec::new(),
                bindings: Vec::new(),
                heap_bindings: Vec::new(),
                push_constant_bytes: None,
                used_by: Vec::new(),
                functions,
                exports: Vec::new(),
                stream_output: None,
                class_linkage: None,
                issue: None,
                language: None,
                source: None,
                line_table: Vec::new(),
            };
            let debug_info = crate::adapter::metal::shader_debug_info(capture, *id, library);
            view.with_debug_info(debug_info.as_ref())
        })
        .collect();
    crate::view::ShadersView { shaders }
}

pub fn profile_view(
    capture: &Capture,
    frame: u32,
    profile: &lampas_metal::Profile,
) -> crate::view::ProfileView {
    let capabilities: Vec<crate::view::ReplayCapabilityView> = profile
        .capabilities
        .iter()
        .map(crate::view::ReplayCapabilityView::from)
        .collect();
    let gpu = match &profile.samples {
        Some(samples) => Some(
            crate::view::GpuProfileView::new(
                &profile_gpu(capture, frame, samples).with_diagnostics(profile.diagnostics.clone()),
            )
            .with_capabilities(capabilities.clone()),
        ),
        None if !profile.diagnostics.is_empty() || !profile.capabilities.is_empty() => Some(
            crate::view::GpuProfileView::new(
                &lampas_model::profile::GpuProfile::default()
                    .with_diagnostics(profile.diagnostics.clone()),
            )
            .with_capabilities(capabilities),
        ),
        None => None,
    };
    crate::view::ProfileView::new(
        profile.frame,
        profile.phases.iter().map(|phase| (phase.name, phase.nanos)),
        profile.total_nanos,
        profile.commands,
        profile.resources,
        profile.submissions,
        profile
            .validation
            .as_ref()
            .map(|validation| crate::view::ValidationView {
                errors: validation.errors,
                messages: validation.messages.clone(),
            }),
        gpu,
    )
}

pub fn profile_text(capture: &Capture, frame: u32, profile: &lampas_metal::Profile) -> String {
    let gpu = match &profile.samples {
        Some(samples) => {
            Some(profile_gpu(capture, frame, samples).with_diagnostics(profile.diagnostics.clone()))
        }
        None if !profile.diagnostics.is_empty() => Some(
            lampas_model::profile::GpuProfile::default()
                .with_diagnostics(profile.diagnostics.clone()),
        ),
        None => None,
    };
    crate::adapter::query_report::replay_profile_text(
        profile.frame,
        profile.phases.iter().map(|phase| (phase.name, phase.nanos)),
        profile.total_nanos,
        profile.commands,
        profile.resources,
        profile.submissions,
        profile
            .validation
            .as_ref()
            .map(|report| (report.errors, report.messages.as_slice())),
        gpu.as_ref(),
    )
}
