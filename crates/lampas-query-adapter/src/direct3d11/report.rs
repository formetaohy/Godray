use std::collections::{BTreeMap, BTreeSet};

use lampas_core::ObjectId;
use lampas_direct3d::d3d11::{self, Capture};
use lampas_direct3d::file::Error as FileError;
use lampas_image::{ImageAspect, ImageView, PixelFormat};
use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;
use lampas_query::{
    Access, AttachmentReport, DrawParameters, Event, EventKind, Frame as QueryFrame,
    HistoryRequest, IndexStream, PipelineInfo, PixelInfo, QueryError, ResourceAccess, ResourceInfo,
    SubmissionInfo, VertexStream,
};

use crate::Error;
use crate::selection::Selection;

fn d3d_error(message: impl Into<String>) -> Error {
    Error::Direct3D(FileError::Windows(message.into()))
}

fn resource_format(kind: &md::ResourceKind) -> Option<PixelFormat> {
    let code = match kind {
        md::ResourceKind::Buffer(_) => return None,
        md::ResourceKind::Texture1D(texture) => texture.format,
        md::ResourceKind::Texture2D(texture) => texture.format,
        md::ResourceKind::Texture3D(texture) => texture.format,
    };
    PixelFormat::from_dxgi_code(code)
}

fn mip_count(width: u32, height: u32, depth: u32) -> u32 {
    let extent = width.max(height).max(depth).max(1);
    u32::BITS - extent.leading_zeros()
}

fn pixel_info(kind: &md::ResourceKind) -> (Option<PixelInfo>, Option<String>) {
    let format = resource_format(kind);
    let info = format.map(|format| {
        let (extent, mips, layers, samples) = match kind {
            md::ResourceKind::Buffer(_) => unreachable!("buffer has no pixel info"),
            md::ResourceKind::Texture1D(desc) => (
                [desc.width, 1, 1],
                if desc.mip_levels == 0 {
                    mip_count(desc.width, 1, 1)
                } else {
                    desc.mip_levels
                },
                desc.array_size.max(1),
                1,
            ),
            md::ResourceKind::Texture2D(desc) => (
                [desc.width, desc.height, 1],
                if desc.mip_levels == 0 {
                    mip_count(desc.width, desc.height, 1)
                } else {
                    desc.mip_levels
                },
                desc.array_size.max(1),
                desc.sample_count.max(1),
            ),
            md::ResourceKind::Texture3D(desc) => (
                [desc.width, desc.height, desc.depth],
                if desc.mip_levels == 0 {
                    mip_count(desc.width, desc.height, desc.depth)
                } else {
                    desc.mip_levels
                },
                1,
                1,
            ),
        };
        PixelInfo {
            format,
            format_name: format.name().to_owned(),
            extent,
            mip_levels: mips,
            layers,
            samples,
        }
    });
    let unreadable = match kind {
        md::ResourceKind::Buffer(_) => None,
        md::ResourceKind::Texture1D(desc) if info.is_none() => Some(format!("0x{:x}", desc.format)),
        md::ResourceKind::Texture2D(desc) if info.is_none() => Some(format!("0x{:x}", desc.format)),
        md::ResourceKind::Texture3D(desc) if info.is_none() => Some(format!("0x{:x}", desc.format)),
        _ => None,
    };
    (info, unreadable)
}

pub fn query_frame(capture: &Capture, frame: u32) -> QueryFrame {
    let mut result = QueryFrame {
        frame,
        events: Vec::new(),
        resources: BTreeMap::new(),
        presented: capture.presented_image(frame),
    };
    for resource in capture.resources.values() {
        let (pixel, unreadable_format) = pixel_info(&resource.resource.kind);
        result.resources.insert(
            resource.id,
            ResourceInfo {
                id: resource.id,
                kind: resource.resource.kind.kind_name().to_owned(),
                name: String::new(),
                pixel,
                unreadable_format,
            },
        );
    }
    let Some(entry) = capture.frames.get(&frame) else {
        return result;
    };
    for (index, command) in entry.commands.iter().enumerate() {
        let accesses = command_accesses(capture, command, 0);
        let mut event = Event::new(
            index as u32 + 1,
            event_kind(command),
            crate::direct3d11::command_description(command),
        )
        .with_accesses(accesses);
        if let Some(draw) = direct_draw_parameters(command) {
            event.draw = Some(draw);
        }
        result.events.push(event);
    }
    result
}

fn direct_draw_parameters(command: &md::Command) -> Option<DrawParameters> {
    match command {
        md::Command::Draw {
            vertex_count,
            start_vertex,
        } => Some(DrawParameters::direct(
            *vertex_count,
            0,
            1,
            *start_vertex,
            0,
            0,
            0,
        )),
        md::Command::DrawIndexed {
            index_count,
            start_index,
            base_vertex,
        } => Some(DrawParameters::direct(
            0,
            *index_count,
            1,
            0,
            *start_index,
            *base_vertex,
            0,
        )),
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex,
            start_instance,
        } => Some(DrawParameters::direct(
            *vertex_count_per_instance,
            0,
            *instance_count,
            *start_vertex,
            0,
            0,
            *start_instance,
        )),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        } => Some(DrawParameters::direct(
            0,
            *index_count_per_instance,
            *instance_count,
            0,
            *start_index,
            *base_vertex,
            *start_instance,
        )),
        _ => None,
    }
}

fn event_kind(command: &md::Command) -> EventKind {
    match command {
        md::Command::Draw { .. }
        | md::Command::DrawIndexed { .. }
        | md::Command::DrawInstanced { .. }
        | md::Command::DrawIndexedInstanced { .. }
        | md::Command::DrawAuto => EventKind::Draw,
        md::Command::DrawInstancedIndirect { .. }
        | md::Command::DrawIndexedInstancedIndirect { .. } => EventKind::ExecuteIndirect,
        md::Command::Dispatch { .. } | md::Command::DispatchIndirect { .. } => EventKind::Dispatch,
        md::Command::ClearRenderTargetView { .. }
        | md::Command::ClearDepthStencilView { .. }
        | md::Command::ClearUnorderedAccessViewUint { .. }
        | md::Command::ClearUnorderedAccessViewFloat { .. }
        | md::Command::ClearView { .. } => EventKind::Clear,
        md::Command::CopyResource { .. }
        | md::Command::CopySubresourceRegion { .. }
        | md::Command::CopySubresourceRegion1 { .. }
        | md::Command::CopyStructureCount { .. } => EventKind::Copy,
        md::Command::UpdateSubresource { .. }
        | md::Command::UpdateSubresource1 { .. }
        | md::Command::MapWrite { .. }
        | md::Command::WriteSubresource { .. } => EventKind::Copy,
        md::Command::ResolveSubresource { .. } => EventKind::Resolve,
        md::Command::GenerateMips(_) => EventKind::Resolve,
        md::Command::CopyTiles { .. } | md::Command::UpdateTiles { .. } => EventKind::CopyTiles,
        md::Command::SetStreamOutputTargets { .. } => EventKind::StreamOutput,
        md::Command::ExecuteCommandList { .. } => EventKind::Execute,
        md::Command::DiscardResource(_) | md::Command::DiscardView { .. } => EventKind::Discard,
        md::Command::TiledResourceBarrier { .. } => EventKind::Barrier,
        md::Command::BeginQuery(_)
        | md::Command::EndQuery(_)
        | md::Command::SetPredication { .. } => EventKind::Query,
        md::Command::SetMarker { .. } | md::Command::BeginEvent { .. } | md::Command::EndEvent => {
            EventKind::Marker
        }
        md::Command::UpdateTileMappings { .. }
        | md::Command::CopyTileMappings { .. }
        | md::Command::ResizeTilePool { .. } => EventKind::State,
        _ => EventKind::Other,
    }
}

fn view_target(capture: &Capture, id: ObjectId) -> (Option<ObjectId>, md::ViewKind) {
    match capture.views.get(&id) {
        Some(view) => (Some(view.resource), view.kind),
        None => (Some(id), md::ViewKind::ShaderResource),
    }
}

fn push_access(out: &mut Vec<ResourceAccess>, resource: ObjectId, access: Access) {
    if !resource.is_none() {
        out.push(ResourceAccess { resource, access });
    }
}

fn push_view(capture: &Capture, out: &mut Vec<ResourceAccess>, id: ObjectId, access: Access) {
    let (resource, _) = view_target(capture, id);
    if let Some(resource) = resource {
        push_access(out, resource, access);
    }
}

fn push_views(
    capture: &Capture,
    out: &mut Vec<ResourceAccess>,
    views: &[Option<ObjectId>],
    access: Access,
) {
    for view in views.iter().flatten() {
        push_view(capture, out, *view, access);
    }
}

fn push_buffers(out: &mut Vec<ResourceAccess>, buffers: &[Option<ObjectId>], access: Access) {
    for buffer in buffers.iter().flatten() {
        push_access(out, *buffer, access);
    }
}

fn command_accesses(capture: &Capture, command: &md::Command, depth: u32) -> Vec<ResourceAccess> {
    let mut out = Vec::new();
    match command {
        md::Command::SetVertexBuffers { slots, .. } => {
            for slot in slots.iter().flatten() {
                push_access(&mut out, slot.resource, Access::Read);
            }
        }
        md::Command::SetIndexBuffer {
            resource: Some(resource),
            ..
        } => push_access(&mut out, *resource, Access::Read),
        md::Command::SetConstantBuffers { buffers, .. }
        | md::Command::SetConstantBufferRanges { buffers, .. } => {
            push_buffers(&mut out, buffers, Access::Read);
        }
        md::Command::SetShaderResources { views, .. } => {
            push_views(capture, &mut out, views, Access::Read);
        }
        md::Command::SetUnorderedAccessViews { views, .. } => {
            push_views(capture, &mut out, views, Access::ReadWrite);
        }
        md::Command::SetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            push_views(capture, &mut out, render_targets, Access::Write);
            if let Some(depth) = depth_stencil {
                push_view(capture, &mut out, *depth, Access::Write);
            }
        }
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets,
            depth_stencil,
            uavs,
            ..
        } => {
            if let Some(render_targets) = render_targets {
                push_views(capture, &mut out, render_targets, Access::Write);
            }
            if let Some(depth) = depth_stencil {
                push_view(capture, &mut out, *depth, Access::Write);
            }
            if let Some(uavs) = uavs {
                push_views(capture, &mut out, uavs, Access::ReadWrite);
            }
        }
        md::Command::ClearRenderTargetView { view, .. }
        | md::Command::ClearDepthStencilView { view, .. }
        | md::Command::ClearUnorderedAccessViewUint { view, .. }
        | md::Command::ClearUnorderedAccessViewFloat { view, .. }
        | md::Command::ClearView { view, .. }
        | md::Command::DiscardView { view, .. } => {
            push_view(capture, &mut out, *view, Access::Write);
        }
        md::Command::DrawInstancedIndirect { buffer, .. }
        | md::Command::DrawIndexedInstancedIndirect { buffer, .. }
        | md::Command::DispatchIndirect { buffer, .. } => {
            push_access(&mut out, *buffer, Access::Read);
        }
        md::Command::SetStreamOutputTargets { targets } => {
            for target in targets.iter().flatten() {
                push_access(&mut out, target.buffer, Access::Write);
            }
        }
        md::Command::CopyStructureCount {
            destination,
            source,
            ..
        } => {
            push_access(&mut out, *destination, Access::Write);
            push_view(capture, &mut out, *source, Access::Read);
        }
        md::Command::CopyResource {
            destination,
            source,
        }
        | md::Command::CopySubresourceRegion {
            destination,
            source,
            ..
        }
        | md::Command::CopySubresourceRegion1 {
            destination,
            source,
            ..
        }
        | md::Command::ResolveSubresource {
            destination,
            source,
            ..
        } => {
            push_access(&mut out, *source, Access::Read);
            push_access(&mut out, *destination, Access::Write);
        }
        md::Command::UpdateSubresource { destination, .. }
        | md::Command::UpdateSubresource1 { destination, .. }
        | md::Command::MapWrite {
            resource: destination,
            ..
        }
        | md::Command::DiscardResource(destination)
        | md::Command::WriteSubresource {
            resource: destination,
            ..
        }
        | md::Command::ResizeTilePool {
            tile_pool: destination,
            ..
        } => push_access(&mut out, *destination, Access::Write),
        md::Command::GenerateMips(view) => {
            push_view(capture, &mut out, *view, Access::ReadWrite);
        }
        md::Command::SetResourceMinLOD { resource, .. } => {
            push_access(&mut out, *resource, Access::State);
        }
        md::Command::TiledResourceBarrier { before, after } => {
            if let Some(before) = before {
                push_access(&mut out, *before, Access::State);
            }
            if let Some(after) = after {
                push_access(&mut out, *after, Access::State);
            }
        }
        md::Command::UpdateTileMappings { update } => {
            push_access(&mut out, update.resource, Access::Write);
            if let Some(tile_pool) = update.tile_pool {
                push_access(&mut out, tile_pool, Access::ReadWrite);
            }
        }
        md::Command::CopyTileMappings { copy } => {
            push_access(&mut out, copy.source, Access::Read);
            push_access(&mut out, copy.destination, Access::Write);
        }
        md::Command::CopyTiles {
            tiled_resource,
            buffer,
            ..
        } => {
            push_access(&mut out, *tiled_resource, Access::ReadWrite);
            push_access(&mut out, *buffer, Access::ReadWrite);
        }
        md::Command::UpdateTiles { destination, .. } => {
            push_access(&mut out, *destination, Access::Write);
        }
        md::Command::AcquireKeyedMutex { resource, .. }
        | md::Command::ReleaseKeyedMutex { resource, .. } => {
            push_access(&mut out, *resource, Access::State);
        }
        md::Command::ExecuteCommandList { list, .. } => {
            if depth < 8
                && let Some(command_list) = capture.command_lists.get(list)
            {
                for inner in &command_list.commands {
                    for access in command_accesses(capture, inner, depth + 1) {
                        if let Some(existing) = out
                            .iter_mut()
                            .find(|candidate| candidate.resource == access.resource)
                        {
                            existing.access = combine_access(existing.access, access.access);
                        } else {
                            out.push(access);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    out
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

pub fn usage_text(capture: &Capture, frame: u32, resource: ObjectId) -> Result<String, Error> {
    let query = query_frame(capture, frame);
    let usage = lampas_query::usage(&query, resource).map_err(|_| Error::MissingResource {
        path: capture.path.clone(),
        resource: resource.raw(),
    })?;
    Ok(crate::query_report::usage_text(&usage))
}

#[derive(Clone, Default)]
struct D3d11DrawState {
    input_layout: Option<ObjectId>,
    vertex_buffers: BTreeMap<u32, md::VertexBufferSlot>,
    index_buffer: Option<Option<ObjectId>>,
    index_format: u32,
    index_offset: u32,
    topology: Option<u32>,
    shaders: [Option<ObjectId>; 6],
    render_targets: Vec<Option<ObjectId>>,
    depth_stencil: Option<ObjectId>,
    viewport_count: usize,
    scissor_count: usize,
    stencil_ref: u32,
    blend_factor: Option<[f32; 4]>,
}

fn stage_index(stage: md::ShaderStage) -> usize {
    stage.code() as usize
}

fn apply_state_command(
    capture: &Capture,
    state: &mut D3d11DrawState,
    command: &md::Command,
    depth: u32,
) {
    match command {
        md::Command::SetInputLayout(layout) => state.input_layout = *layout,
        md::Command::SetVertexBuffers { start_slot, slots } => {
            if slots.is_empty() {
                state.vertex_buffers.retain(|slot, _| *slot < *start_slot);
            } else {
                for (offset, slot) in slots.iter().enumerate() {
                    let index = *start_slot + offset as u32;
                    match slot {
                        Some(slot) => {
                            state.vertex_buffers.insert(index, *slot);
                        }
                        None => {
                            state.vertex_buffers.remove(&index);
                        }
                    }
                }
            }
        }
        md::Command::SetIndexBuffer {
            resource,
            format,
            offset,
        } => {
            state.index_buffer = Some(*resource);
            state.index_format = *format;
            state.index_offset = *offset;
        }
        md::Command::SetPrimitiveTopology(topology) => state.topology = Some(*topology),
        md::Command::SetShader {
            stage,
            shader,
            class_instances,
        } => {
            let slot = &mut state.shaders[stage_index(*stage)];
            *slot = if class_instances.is_empty() {
                *shader
            } else {
                class_instances.iter().flatten().next().copied()
            };
        }
        md::Command::SetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            state.render_targets = render_targets.clone();
            state.depth_stencil = *depth_stencil;
        }
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets: Some(render_targets),
            depth_stencil,
            ..
        } => {
            state.render_targets = render_targets.clone();
            state.depth_stencil = *depth_stencil;
        }
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            depth_stencil: Some(depth),
            ..
        } => {
            state.depth_stencil = Some(*depth);
        }
        md::Command::SetBlendState { factor, .. } => state.blend_factor = Some(*factor),
        md::Command::SetDepthStencilState { stencil_ref, .. } => state.stencil_ref = *stencil_ref,
        md::Command::SetViewports(viewports) => state.viewport_count = viewports.len(),
        md::Command::SetScissorRects(rects) => state.scissor_count = rects.len(),
        md::Command::ClearState => *state = D3d11DrawState::default(),
        md::Command::ExecuteCommandList {
            list,
            restore_state,
        } => {
            if depth < 8
                && let Some(definition) = capture.command_lists.get(list)
            {
                let mut inner = state.clone();
                for command in &definition.commands {
                    apply_state_command(capture, &mut inner, command, depth + 1);
                }
                if !*restore_state {
                    *state = inner;
                }
            }
        }
        _ => {}
    }
}

fn d3d11_state(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Result<(D3d11DrawState, &md::Command), Error> {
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
    let mut state = D3d11DrawState::default();
    for command in commands.iter().take(event as usize - 1) {
        apply_state_command(capture, &mut state, command, 0);
    }
    Ok((state, commands[event as usize - 1]))
}

fn view_label(capture: &Capture, view: ObjectId) -> (String, Option<ObjectId>) {
    match capture.views.get(&view) {
        Some(entry) => (
            format!("view:{}(resource {})", view.raw(), entry.resource.raw()),
            Some(entry.resource),
        ),
        None => (format!("view:{view}"), None),
    }
}

pub fn draw_text(capture: &Capture, frame: u32, event: u32) -> Result<String, Error> {
    let (state, command) = d3d11_state(capture, frame, event)?;
    let mut report = lampas_query::DrawReport::new(
        frame,
        event,
        crate::direct3d11::command_description(command),
    );
    let compute = matches!(
        command,
        md::Command::Dispatch { .. } | md::Command::DispatchIndirect { .. }
    );
    report.pipeline = if compute {
        state.shaders[stage_index(md::ShaderStage::Compute)]
    } else {
        state.shaders[stage_index(md::ShaderStage::Vertex)]
    };
    if report.pipeline.is_some() {
        report.pipeline_kind = Some(if compute {
            "pipeline-compute".to_owned()
        } else {
            "pipeline-graphics".to_owned()
        });
        let shader = |stage: md::ShaderStage| {
            state.shaders[stage_index(stage)]
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        };
        report.pipeline_detail = Some(format!(
            "vs={} ps={} gs={} hs={} ds={} cs={} input={} topology={}",
            shader(md::ShaderStage::Vertex),
            shader(md::ShaderStage::Pixel),
            shader(md::ShaderStage::Geometry),
            shader(md::ShaderStage::Hull),
            shader(md::ShaderStage::Domain),
            shader(md::ShaderStage::Compute),
            state
                .input_layout
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            state
                .topology
                .map_or_else(|| "none".to_owned(), |value| value.to_string())
        ));
    }
    for target in state.render_targets.iter().flatten() {
        let (label, resource) = view_label(capture, *target);
        report
            .render_targets
            .push(AttachmentReport { label, resource });
    }
    if let Some(depth) = state.depth_stencil {
        let (label, resource) = view_label(capture, depth);
        report.depth = Some(AttachmentReport { label, resource });
    }
    report.topology = state.topology;
    report.viewports = state.viewport_count;
    report.scissors = state.scissor_count;
    report.stencil_ref = state.stencil_ref;
    report.blend_factor = state.blend_factor;
    if let Some(Some(resource)) = state.index_buffer {
        report.index_buffer = Some(IndexStream {
            resource,
            offset: u64::from(state.index_offset),
            format: state.index_format,
        });
    }
    for (slot, binding) in &state.vertex_buffers {
        report.vertex_buffers.push(VertexStream {
            binding: *slot,
            resource: binding.resource,
            offset: u64::from(binding.offset),
            size: None,
            stride: u64::from(binding.stride),
        });
    }
    let accesses = command_accesses(capture, command, 0);
    let unique: BTreeSet<u32> = accesses
        .iter()
        .map(|access| access.resource.raw())
        .collect();
    report.resources = unique.into_iter().map(ObjectId::from_raw).collect();
    Ok(crate::query_report::draw_text(&report))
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
    let query = query_frame(capture, frame);
    let request = HistoryRequest {
        image: resource,
        x,
        y,
        mip_level: mip,
        array_layer: layer,
        aspect,
    };
    let mut history = lampas_query::history(&query, request, None, None)
        .map_err(|error| map_history_error(error, &capture.path, resource, aspect))?;
    let selection = Selection {
        mip_level: mip,
        array_layer: layer,
        sample: 0,
        aspect: Some(crate::selection::AspectChoice::Aspect(aspect)),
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
    history.end = sample_pixel(capture, resource, ContentStage::End, frame, selection, x, y)?;
    let mut out = crate::query_report::history_text(&history, events_limit);
    if validate {
        let comparison = lampas_direct3d::windows::replay_d3d11(capture, frame, false, true)?;
        if let Some(validation) = comparison.validation {
            use std::fmt::Write as _;
            let _ = writeln!(out, "validation errors {}", validation.errors);
            for message in &validation.messages {
                let _ = writeln!(out, "validation {message}");
            }
            if validation.errors > 0 {
                return Err(Error::Direct3D11Validation {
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
        QueryError::NotImage(_) => d3d_error(format!(
            "Direct3D 11 resource {} is a buffer and has no pixels",
            resource.raw()
        )),
        QueryError::UnreadableFormat { image, format } => d3d_error(format!(
            "Direct3D 11 resource {} uses format {format}, which pixel history cannot read",
            image.raw()
        )),
        QueryError::MissingSubresource { image, mip, layer } => Error::MissingSubresource {
            id: image.raw(),
            mip,
            layer,
        },
        QueryError::PixelOutside {
            extent, mip, x, y, ..
        } => d3d_error(format!(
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
    let entry = capture.resource(resource)?;
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
        return Err(d3d_error(format!(
            "Direct3D 11 resource {} is a buffer and has no pixels",
            resource.raw()
        )));
    }
    let Some(data) = capture.content(frame, resource, stage) else {
        return Ok(None);
    };
    let format = resource_format(&entry.resource.kind).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 texture format has no pixel decoder for resource {}",
            resource.raw()
        ))
    })?;
    let (bytes, aspect, extent, row_pitch) =
        sampled_view(entry, data, selection, format, resource)?;
    let view = ImageView::new(format, aspect, extent, row_pitch, bytes)
        .map_err(|error| d3d_error(format!("Direct3D 11 texture view failed: {error}")))?;
    let value = view
        .texel_rgba32f([x, y])
        .map_err(|error| d3d_error(format!("Direct3D 11 pixel read failed: {error}")))?;
    Ok(Some(value))
}

type SampledView<'a> = (&'a [u8], ImageAspect, [u32; 3], u32);

fn sampled_view<'a>(
    entry: &d3d11::Resource,
    data: &'a [u8],
    selection: Selection,
    format: PixelFormat,
    resource: ObjectId,
) -> Result<SampledView<'a>, Error> {
    if let md::ResourceKind::Texture2D(texture) = &entry.resource.kind
        && texture.sample_count > 1
    {
        let layout = lampas_direct3d::layout::msaa_layout11(texture).map_err(d3d_error)?;
        if selection.mip_level != 0
            || selection.array_layer >= layout.layers
            || selection.sample >= layout.sample_count
        {
            return Err(Error::MissingSubresource {
                id: resource.raw(),
                mip: selection.mip_level,
                layer: selection.array_layer,
            });
        }
        let aspect = match selection.aspect {
            Some(crate::selection::AspectChoice::Aspect(aspect)) => aspect,
            Some(crate::selection::AspectChoice::Recombined) => {
                return Err(d3d_error(
                    "Direct3D 11 recombined plane export is not supported yet",
                ));
            }
            None => default_aspect(format),
        };
        let slice = layout
            .slices
            .iter()
            .find(|slice| {
                slice.aspect == aspect
                    && slice.layer == selection.array_layer
                    && slice.sample == selection.sample
            })
            .ok_or_else(|| {
                d3d_error(format!(
                    "Direct3D 11 multisampled texture has no {} plane for sample {}",
                    aspect.name(),
                    selection.sample
                ))
            })?;
        let start = usize::try_from(slice.offset)
            .map_err(|_| d3d_error("Direct3D 11 multisample slice offset overflow"))?;
        let len = usize::try_from(slice.len)
            .map_err(|_| d3d_error("Direct3D 11 multisample slice size overflow"))?;
        let bytes = data
            .get(start..start + len)
            .ok_or_else(|| d3d_error("Direct3D 11 multisampled texture content is truncated"))?;
        return Ok((
            bytes,
            aspect,
            [layout.width, layout.height, 1],
            slice.row_bytes,
        ));
    }
    if let Some(layout) = d3d11::planar_layout(&entry.resource.kind).map_err(d3d_error)? {
        if selection.mip_level != 0
            || selection.array_layer >= layout.layers
            || selection.sample != 0
        {
            return Err(Error::MissingSubresource {
                id: resource.raw(),
                mip: selection.mip_level,
                layer: selection.array_layer,
            });
        }
        let aspect = match selection.aspect {
            Some(crate::selection::AspectChoice::Aspect(aspect)) => aspect,
            Some(crate::selection::AspectChoice::Recombined) => {
                return Err(d3d_error(
                    "Direct3D 11 recombined plane export must select a plane image",
                ));
            }
            None => default_aspect(format),
        };
        let slice = layout
            .slices
            .iter()
            .find(|slice| slice.layer == selection.array_layer && slice.aspect == aspect)
            .ok_or(Error::MissingSubresourceAspect {
                id: resource.raw(),
                mip: selection.mip_level,
                layer: selection.array_layer,
                aspect: aspect.name(),
            })?;
        let start = usize::try_from(slice.offset)
            .map_err(|_| d3d_error("Direct3D 11 planar slice offset overflow"))?;
        let len = usize::try_from(slice.len)
            .map_err(|_| d3d_error("Direct3D 11 planar slice size overflow"))?;
        let bytes = data
            .get(start..start + len)
            .ok_or_else(|| d3d_error("Direct3D 11 planar texture content is truncated"))?;
        return Ok((bytes, aspect, slice.extent, slice.row_bytes));
    }
    if selection.sample != 0 {
        return Err(d3d_error(format!(
            "Direct3D 11 resource {resource} has no captured sample {}",
            selection.sample
        )));
    }
    let slices = d3d11::resource_slices(&entry.resource.kind, data).map_err(d3d_error)?;
    let (slice, bytes) = slices
        .iter()
        .find(|(slice, _)| slice.mip == selection.mip_level && slice.layer == selection.array_layer)
        .ok_or(Error::MissingSubresource {
            id: resource.raw(),
            mip: selection.mip_level,
            layer: selection.array_layer,
        })?;
    let aspect = match selection.aspect {
        Some(crate::selection::AspectChoice::Aspect(aspect)) => aspect,
        Some(crate::selection::AspectChoice::Recombined) => {
            return Err(d3d_error(
                "Direct3D 11 recombined plane export is not supported yet",
            ));
        }
        None => default_aspect(format),
    };
    let layout = format.aspect_layout(aspect).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 format {format} has no {} aspect",
            aspect.name()
        ))
    })?;
    if layout.element_bytes != format.block().bytes {
        return Err(d3d_error(format!(
            "Direct3D 11 format {format} cannot read {} independently from its packed storage",
            aspect.name()
        )));
    }
    Ok((
        bytes,
        aspect,
        [slice.width, slice.height, slice.depth],
        slice.row_bytes,
    ))
}

fn default_aspect(format: PixelFormat) -> ImageAspect {
    if format.is_multiplanar() {
        ImageAspect::Plane0
    } else if format.is_depth() {
        ImageAspect::Depth
    } else {
        ImageAspect::Color
    }
}

pub fn geometry_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    instance: u32,
    sub: Option<u32>,
    first: u32,
    count: Option<u32>,
) -> Result<String, Error> {
    let mut buffers = EventBuffers::new(capture, frame, event);
    let input = geometry_input(capture, frame, event, &mut buffers)?;
    let contents = geometry_contents(&mut buffers, &input)?;
    let selection = lampas_query::geometry::Selection {
        instance,
        sub: sub.unwrap_or(0),
        first,
        count,
    };
    let text = match sub {
        Some(_) => crate::query_report::geometry_text(&input.decode(&contents, selection)?),
        None if input.draws.len() == 1 => {
            crate::query_report::geometry_text(&input.decode(&contents, selection)?)
        }
        None => {
            let mut text = crate::query_report::geometry_draws_text(&input.draw_list());
            if let Some(count) = count {
                for sub in 0..input.draws.len() as u32 {
                    let geometry = input.decode(
                        &contents,
                        lampas_query::geometry::Selection {
                            instance,
                            sub,
                            first,
                            count: Some(count),
                        },
                    )?;
                    text.push_str(&crate::query_report::geometry_text(&geometry));
                }
            }
            text
        }
    };
    Ok(text)
}

struct EventBuffers<'a> {
    capture: &'a Capture,
    frame: u32,
    event: u32,
    written: BTreeSet<ObjectId>,
    contents: BTreeMap<ObjectId, Vec<u8>>,
}

impl<'a> EventBuffers<'a> {
    fn new(capture: &'a Capture, frame: u32, event: u32) -> Self {
        let query = query_frame(capture, frame);
        let mut written = BTreeSet::new();
        for candidate in &query.events {
            if candidate.id >= event {
                continue;
            }
            for access in &candidate.accesses {
                if access.access.is_write() {
                    written.insert(access.resource);
                }
            }
        }
        Self {
            capture,
            frame,
            event,
            written,
            contents: BTreeMap::new(),
        }
    }

    fn ensure(&mut self, buffers: &[ObjectId]) -> Result<(), Error> {
        let mut replayed = Vec::new();
        for &buffer in buffers {
            if self.contents.contains_key(&buffer) || replayed.contains(&buffer) {
                continue;
            }
            if self.written.contains(&buffer) {
                replayed.push(buffer);
            } else {
                let data = self
                    .capture
                    .content(self.frame, buffer, ContentStage::Start)
                    .ok_or(Error::GeometryQuery(
                        lampas_query::geometry::Error::MissingBufferContent { buffer },
                    ))?;
                self.contents.insert(buffer, data.to_vec());
            }
        }
        if replayed.is_empty() {
            return Ok(());
        }
        let loaded = lampas_direct3d::windows::read_buffers_at_event_d3d11(
            self.capture,
            self.frame,
            self.event,
            false,
            &replayed,
        )?;
        for (buffer, data) in loaded {
            self.contents.insert(buffer, data);
        }
        for buffer in replayed {
            if !self.contents.contains_key(&buffer) {
                return Err(Error::GeometryQuery(
                    lampas_query::geometry::Error::MissingBufferContent { buffer },
                ));
            }
        }
        Ok(())
    }

    fn data(&self, buffer: ObjectId) -> Result<&[u8], Error> {
        self.contents
            .get(&buffer)
            .map(Vec::as_slice)
            .ok_or(Error::GeometryQuery(
                lampas_query::geometry::Error::MissingBufferContent { buffer },
            ))
    }
}

fn geometry_contents(
    buffers: &mut EventBuffers<'_>,
    input: &lampas_query::geometry::Input,
) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
    let ranges = input.ranges();
    buffers.ensure(&ranges)?;
    let mut contents = BTreeMap::new();
    for buffer in ranges {
        contents.insert(buffer, buffers.data(buffer)?.to_vec());
    }
    Ok(contents)
}

fn draw_state_parts(
    capture: &Capture,
    state: &D3d11DrawState,
    event: u32,
) -> Result<
    (
        Vec<lampas_query::geometry::Attribute>,
        Vec<lampas_query::geometry::Binding>,
    ),
    Error,
> {
    let layout_id = state
        .input_layout
        .ok_or_else(|| d3d_error(format!("event {event} has no input layout")))?;
    let layout = capture.input_layouts.get(&layout_id).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 input layout {} is missing",
            layout_id.raw()
        ))
    })?;
    let mut next_offset: BTreeMap<u32, u32> = BTreeMap::new();
    let mut attributes = Vec::with_capacity(layout.elements.len());
    for (location, element) in layout.elements.iter().enumerate() {
        let format = PixelFormat::from_dxgi_code(element.format).ok_or_else(|| {
            d3d_error(format!(
                "vertex attribute {location} uses Direct3D 11 format 0x{:x}, which geometry cannot decode",
                element.format
            ))
        })?;
        let offset = if element.aligned_byte_offset == u32::MAX {
            *next_offset.entry(element.input_slot).or_insert(0)
        } else {
            element.aligned_byte_offset
        };
        let end = offset
            .checked_add(format.block().bytes)
            .ok_or_else(|| d3d_error("Direct3D 11 input layout offset overflow"))?;
        next_offset.insert(element.input_slot, end);
        attributes.push(lampas_query::geometry::Attribute {
            location: location as u32,
            binding: element.input_slot,
            offset: u64::from(offset),
            format,
        });
    }
    let mut bindings = Vec::new();
    for (slot, binding) in &state.vertex_buffers {
        let per_instance = layout
            .elements
            .iter()
            .any(|element| element.input_slot == *slot && element.input_slot_class == 1);
        let divisor = layout
            .elements
            .iter()
            .filter(|element| element.input_slot == *slot)
            .map(|element| element.instance_data_step_rate.max(1))
            .max()
            .unwrap_or(1);
        bindings.push(lampas_query::geometry::Binding {
            binding: *slot,
            buffer: binding.resource,
            offset: u64::from(binding.offset),
            stride: u64::from(binding.stride),
            per_instance,
            divisor,
        });
    }
    Ok((attributes, bindings))
}

fn geometry_index(
    state: &D3d11DrawState,
    event: u32,
    indexed: bool,
) -> Result<Option<lampas_query::geometry::IndexBinding>, Error> {
    if !indexed {
        return Ok(None);
    }
    let resource = match state.index_buffer {
        Some(Some(resource)) => resource,
        _ => {
            return Err(Error::GeometryQuery(
                lampas_query::geometry::Error::MissingIndexBuffer { event },
            ));
        }
    };
    let format = match state.index_format {
        57 => lampas_query::geometry::IndexFormat::U16,
        42 => lampas_query::geometry::IndexFormat::U32,
        62 => lampas_query::geometry::IndexFormat::U8,
        code => {
            return Err(Error::GeometryQuery(
                lampas_query::geometry::Error::UnsupportedIndexType { event, bytes: code },
            ));
        }
    };
    Ok(Some(lampas_query::geometry::IndexBinding {
        buffer: resource,
        offset: u64::from(state.index_offset),
        format,
    }))
}

struct GeometryDraw {
    parameters: DrawParameters,
    attributes: Vec<lampas_query::geometry::Attribute>,
    bindings: Vec<lampas_query::geometry::Binding>,
    index: Option<lampas_query::geometry::IndexBinding>,
    indexed: bool,
    indirect: bool,
}

fn geometry_draw_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::Draw { .. }
            | md::Command::DrawIndexed { .. }
            | md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DrawInstancedIndirect { .. }
            | md::Command::DrawIndexedInstancedIndirect { .. }
            | md::Command::DrawAuto
    )
}

fn command_draw(
    capture: &Capture,
    frame: u32,
    event: u32,
    command: &md::Command,
    state: &D3d11DrawState,
    buffers: &mut EventBuffers<'_>,
    stream_vertices: &mut Option<BTreeMap<ObjectId, u64>>,
    inside_list: bool,
) -> Result<GeometryDraw, Error> {
    let (indexed, indirect, parameters) = match command {
        md::Command::Draw { .. }
        | md::Command::DrawIndexed { .. }
        | md::Command::DrawInstanced { .. }
        | md::Command::DrawIndexedInstanced { .. } => (
            matches!(
                command,
                md::Command::DrawIndexed { .. } | md::Command::DrawIndexedInstanced { .. }
            ),
            false,
            direct_draw_parameters(command).expect("draw parameters"),
        ),
        md::Command::DrawInstancedIndirect { buffer, offset } => {
            buffers.ensure(&[*buffer])?;
            let data = buffers.data(*buffer)?;
            let values = read_words(data, u64::from(*offset), 4, *buffer, event)?;
            (
                false,
                true,
                DrawParameters::direct(values[0], 0, values[1], values[2], 0, 0, values[3]),
            )
        }
        md::Command::DrawIndexedInstancedIndirect { buffer, offset } => {
            buffers.ensure(&[*buffer])?;
            let data = buffers.data(*buffer)?;
            let values = read_words(data, u64::from(*offset), 5, *buffer, event)?;
            (
                true,
                true,
                DrawParameters::direct(
                    0,
                    values[0],
                    values[1],
                    0,
                    values[2],
                    values[3] as i32,
                    values[4],
                ),
            )
        }
        md::Command::DrawAuto => {
            if inside_list {
                return Err(d3d_error(format!(
                    "Direct3D 11 geometry cannot decode draw-auto inside a command list at event {event}"
                )));
            }
            if stream_vertices.is_none() {
                let loaded = lampas_direct3d::windows::read_stream_output_vertices_d3d11(
                    capture, frame, event, false,
                )?;
                *stream_vertices = Some(loaded);
            }
            let target = state
                .vertex_buffers
                .get(&0)
                .map(|binding| binding.resource)
                .ok_or_else(|| {
                    d3d_error(format!(
                        "Direct3D 11 event {event} draw-auto has no vertex buffer bound at slot 0"
                    ))
                })?;
            let count = stream_vertices
                .as_ref()
                .and_then(|vertices| vertices.get(&target).copied())
                .unwrap_or(0);
            let count = u32::try_from(count)
                .map_err(|_| d3d_error("Direct3D 11 draw-auto vertex count overflow"))?;
            (
                false,
                false,
                DrawParameters::direct(count, 0, 1, 0, 0, 0, 0),
            )
        }
        _ => {
            return Err(d3d_error(format!("event {event} is not a draw")));
        }
    };
    let (attributes, bindings) = draw_state_parts(capture, state, event)?;
    let index = geometry_index(state, event, indexed)?;
    Ok(GeometryDraw {
        parameters,
        attributes,
        bindings,
        index,
        indexed,
        indirect,
    })
}

fn collect_command_list_draws(
    capture: &Capture,
    frame: u32,
    event: u32,
    list_id: ObjectId,
    state: &mut D3d11DrawState,
    buffers: &mut EventBuffers<'_>,
    stream_vertices: &mut Option<BTreeMap<ObjectId, u64>>,
    depth: u32,
    out: &mut Vec<GeometryDraw>,
) -> Result<(), Error> {
    if depth >= 8 {
        return Err(d3d_error(
            "Direct3D 11 command list nesting exceeds 8 levels",
        ));
    }
    let definition = capture.command_lists.get(&list_id).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 command list {} is missing in capture",
            list_id.raw()
        ))
    })?;
    for command in &definition.commands {
        match command {
            md::Command::ExecuteCommandList {
                list,
                restore_state,
            } => {
                let mut inner = state.clone();
                collect_command_list_draws(
                    capture,
                    frame,
                    event,
                    *list,
                    &mut inner,
                    buffers,
                    stream_vertices,
                    depth + 1,
                    out,
                )?;
                if !*restore_state {
                    *state = inner;
                }
            }
            _ if geometry_draw_command(command) => {
                out.push(command_draw(
                    capture,
                    frame,
                    event,
                    command,
                    state,
                    buffers,
                    stream_vertices,
                    true,
                )?);
            }
            _ => apply_state_command(capture, state, command, depth + 1),
        }
    }
    Ok(())
}

fn geometry_input(
    capture: &Capture,
    frame: u32,
    event: u32,
    buffers: &mut EventBuffers<'_>,
) -> Result<lampas_query::geometry::Input, Error> {
    let (state, command) = d3d11_state(capture, frame, event)?;
    let mut stream_vertices = None;
    let mut draws = Vec::new();
    match command {
        md::Command::ExecuteCommandList { list, .. } => {
            let mut state = state.clone();
            collect_command_list_draws(
                capture,
                frame,
                event,
                *list,
                &mut state,
                buffers,
                &mut stream_vertices,
                0,
                &mut draws,
            )?;
            if draws.is_empty() {
                return Err(d3d_error(format!("event {event} issues no draw")));
            }
        }
        _ if geometry_draw_command(command) => {
            draws.push(command_draw(
                capture,
                frame,
                event,
                command,
                &state,
                buffers,
                &mut stream_vertices,
                false,
            )?);
        }
        _ => return Err(d3d_error(format!("event {event} is not a draw"))),
    }
    let label = crate::direct3d11::command_description(command);
    if draws.len() == 1 {
        let draw = draws.remove(0);
        return Ok(lampas_query::geometry::Input {
            event,
            label,
            indexed: draw.indexed,
            indirect: draw.indirect,
            draws: vec![draw.parameters],
            attributes: draw.attributes,
            bindings: draw.bindings,
            index: draw.index,
            restart: None,
            draw_states: BTreeMap::new(),
        });
    }
    let mut indexed = false;
    let mut indirect = false;
    let mut parameters = Vec::with_capacity(draws.len());
    let mut draw_states = BTreeMap::new();
    for (sub, draw) in draws.into_iter().enumerate() {
        let sub = sub as u32;
        indexed |= draw.indexed;
        indirect |= draw.indirect;
        let mut draw_parameters = draw.parameters;
        draw_parameters.sub = sub;
        parameters.push(draw_parameters);
        draw_states.insert(
            sub,
            lampas_query::geometry::DrawState {
                indexed: draw.indexed,
                attributes: Some(draw.attributes),
                bindings: draw.bindings,
                index: draw.index,
                restart: None,
            },
        );
    }
    Ok(lampas_query::geometry::Input {
        event,
        label,
        indexed,
        indirect,
        draws: parameters,
        attributes: Vec::new(),
        bindings: Vec::new(),
        index: None,
        restart: None,
        draw_states,
    })
}

fn read_words(
    data: &[u8],
    offset: u64,
    count: usize,
    buffer: ObjectId,
    event: u32,
) -> Result<Vec<u32>, Error> {
    let start = usize::try_from(offset).map_err(|_| {
        d3d_error(format!(
            "Direct3D 11 indirect draw {} offset overflow",
            event
        ))
    })?;
    let end = start.checked_add(count * 4).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 indirect draw {} offset overflow",
            event
        ))
    })?;
    if end > data.len() {
        return Err(d3d_error(format!(
            "Direct3D 11 indirect draw {event} reads past the {}-byte buffer {}",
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

pub fn pipelines(capture: &Capture) -> Vec<PipelineInfo> {
    let mut pipelines = Vec::new();
    for (id, shader) in &capture.shaders {
        let mut fields = vec![
            ("stage".to_owned(), shader.stage.name().to_owned()),
            ("bytes".to_owned(), shader.bytecode.len().to_string()),
        ];
        if shader.stream_output.is_some() {
            fields.push(("streamOutput".to_owned(), "true".to_owned()));
        }
        if let Some(linkage) = shader.class_linkage {
            fields.push(("linkage".to_owned(), linkage.raw().to_string()));
        }
        pipelines.push(PipelineInfo {
            id: *id,
            kind: "shader".to_owned(),
            fields,
        });
    }
    pipelines
}

pub fn pipelines_text(capture: &Capture) -> String {
    crate::query_report::pipelines_text(&pipelines(capture))
}

pub fn submissions(capture: &Capture, frame: u32) -> Vec<SubmissionInfo> {
    let Some(entry) = capture.frames.get(&frame) else {
        return Vec::new();
    };
    let mut rows = vec![SubmissionInfo {
        sequence: 1,
        kind: "execute".to_owned(),
        queue: "0".to_owned(),
        detail: format!("commands {}", entry.commands.len()),
    }];
    if let Some(present) = entry.present {
        rows.push(SubmissionInfo {
            sequence: 2,
            kind: "present".to_owned(),
            queue: "-".to_owned(),
            detail: format!(
                "swapchain {} image {} image-index {} sync {} flags {:#x}",
                present.swapchain.raw(),
                present.image.raw(),
                present.image_index,
                present.sync_interval,
                present.flags
            ),
        });
    }
    rows
}

pub fn submissions_text(capture: &Capture, frame: u32) -> String {
    crate::query_report::submissions_text(&submissions(capture, frame))
}

pub fn timing_text() -> String {
    crate::query_report::timing_text(None)
}
