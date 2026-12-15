use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lampas_core::ObjectId;
use lampas_direct3d::file::{Capture, Error as FileError};
use lampas_direct3d::windows::Profile;
use lampas_image::{ImageAspect, PixelFormat};
use lampas_model::ContentStage;
use lampas_model::direct3d as md;
use lampas_query::{
    Access, AttachmentReport, DrawParameters, Event, EventKind, Frame as QueryFrame,
    HistoryRequest, IndexStream, PipelineInfo, PixelInfo, QueryError, QueryValues, ResourceAccess,
    ResourceInfo, SubmissionInfo, TimestampSample, TimingInfo, VertexStream,
};

use crate::content::Selection;
use crate::direct3d::descriptor_resource;
use crate::direct3d_content::sample_pixel;
use crate::{Error, ImageAspectArg};

pub(crate) fn query_frame(capture: &Capture, frame: u32) -> QueryFrame {
    let mut result = QueryFrame {
        frame,
        events: Vec::new(),
        resources: std::collections::BTreeMap::new(),
        presented: capture
            .frames
            .get(&frame)
            .and_then(|entry| entry.present)
            .map(|p| p.image),
    };
    for resource in capture.resources.values() {
        let desc = &resource.resource;
        let pixel = match &desc.kind {
            md::ResourceKind::Buffer { .. } => None,
            md::ResourceKind::Texture(texture) => desc.pixel_format().map(|format| {
                let extent = match texture.dimension {
                    md::TextureDimension::Texture3D => [
                        texture.width as u32,
                        texture.height,
                        u32::from(texture.depth_or_array_size),
                    ],
                    md::TextureDimension::Texture1D | md::TextureDimension::Texture2D => {
                        [texture.width as u32, texture.height, 1]
                    }
                };
                let layers = match texture.dimension {
                    md::TextureDimension::Texture3D => 1,
                    md::TextureDimension::Texture1D | md::TextureDimension::Texture2D => {
                        u32::from(texture.depth_or_array_size.max(1))
                    }
                };
                PixelInfo {
                    format,
                    format_name: format.name().to_owned(),
                    extent,
                    mip_levels: u32::from(texture.mip_levels.max(1)),
                    layers,
                    samples: texture.sample_count.max(1),
                }
            }),
        };
        let unreadable_format = match &desc.kind {
            md::ResourceKind::Buffer { .. } => None,
            md::ResourceKind::Texture(texture) if pixel.is_none() => {
                Some(format!("0x{:x}", texture.format))
            }
            md::ResourceKind::Texture(_) => None,
        };
        result.resources.insert(
            resource.id,
            ResourceInfo {
                id: resource.id,
                kind: desc.kind.kind_name().to_owned(),
                name: resource.name.clone(),
                pixel,
                unreadable_format,
            },
        );
    }
    let Some(entry) = capture.frames.get(&frame) else {
        return result;
    };
    for (index, command) in entry.commands().enumerate() {
        let accesses = command_accesses(capture, frame, command)
            .into_iter()
            .map(|(resource, access)| ResourceAccess { resource, access })
            .collect();
        let mut event = Event::new(
            index as u32 + 1,
            event_kind(command),
            crate::direct3d::command_description(command),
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
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex_location,
            start_instance_location,
        } => Some(DrawParameters::direct(
            *vertex_count_per_instance,
            0,
            *instance_count,
            *start_vertex_location,
            0,
            0,
            *start_instance_location,
        )),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index_location,
            base_vertex_location,
            start_instance_location,
        } => Some(DrawParameters::direct(
            0,
            *index_count_per_instance,
            *instance_count,
            0,
            *start_index_location,
            *base_vertex_location,
            *start_instance_location,
        )),
        _ => None,
    }
}

fn event_kind(command: &md::Command) -> EventKind {
    match command {
        md::Command::DrawInstanced { .. } | md::Command::DrawIndexedInstanced { .. } => {
            EventKind::Draw
        }
        md::Command::Dispatch { .. } => EventKind::Dispatch,
        md::Command::DispatchMesh { .. } => EventKind::DispatchMesh,
        md::Command::DispatchRays { .. } => EventKind::DispatchRays,
        md::Command::DispatchGraph { .. } => EventKind::DispatchGraph,
        md::Command::ClearDepthStencilView { .. }
        | md::Command::ClearRenderTargetView { .. }
        | md::Command::ClearUnorderedAccessViewUint { .. }
        | md::Command::ClearUnorderedAccessViewFloat { .. }
        | md::Command::ClearBoundDepthStencilView { .. }
        | md::Command::ClearBoundRenderTargetViews { .. }
        | md::Command::ClearTextureSubresources { .. } => EventKind::Clear,
        md::Command::CopyBufferRegion { .. }
        | md::Command::CopyResource { .. }
        | md::Command::CopyBufferRegions { .. }
        | md::Command::CopyResources { .. }
        | md::Command::FillBuffers { .. } => EventKind::Copy,
        md::Command::CopyTextureRegion { .. } | md::Command::CopyTextureRegions { .. } => {
            EventKind::CopyTexture
        }
        md::Command::CopyTiles { .. } | md::Command::CopyTilesAsync { .. } => EventKind::CopyTiles,
        md::Command::ResolveSubresource { .. } => EventKind::Resolve,
        md::Command::ResolveSubresourceRegion { .. }
        | md::Command::ResolveSubresourceRegionAsync { .. } => EventKind::ResolveRegion,
        md::Command::ResolveQueryData { .. } | md::Command::ResolveQueryDataAsync { .. } => {
            EventKind::ResolveQuery
        }
        md::Command::WriteBufferImmediate { .. } => EventKind::WriteImmediate,
        md::Command::ExecuteIndirect { .. } => EventKind::ExecuteIndirect,
        md::Command::SOSetTargets { .. } => EventKind::StreamOutput,
        md::Command::BeginRenderPass { .. } | md::Command::EndRenderPass => EventKind::RenderPass,
        md::Command::AtomicCopyBuffer { .. } => EventKind::AtomicCopy,
        md::Command::DiscardResource { .. } => EventKind::Discard,
        md::Command::BuildRaytracingAccelerationStructure { .. } => {
            EventKind::BuildAccelerationStructure
        }
        md::Command::EmitRaytracingPostbuildInfo { .. } => EventKind::EmitPostbuild,
        md::Command::CopyRaytracingAccelerationStructure { .. } => {
            EventKind::CopyAccelerationStructure
        }
        md::Command::SetProgram { .. } | md::Command::SetStateObject { .. } => EventKind::State,
        md::Command::FenceWaitBarrier { .. } | md::Command::FenceSignalBarrier { .. } => {
            EventKind::Barrier
        }
        md::Command::LinearAlgebraMatrixConversion { .. } => EventKind::Convert,
        md::Command::CopyDescriptors { .. } => EventKind::CopyDescriptors,
        md::Command::ExecuteIndirectRtasOperations { .. } => {
            EventKind::AccelerationStructureOperation
        }
        _ => EventKind::Other,
    }
}

fn descriptor_resource_access(
    capture: &Capture,
    frame: u32,
    reference: md::DescriptorRef,
    access: Access,
    out: &mut Vec<(ObjectId, Access)>,
) {
    if let Some(resource) = descriptor_resource(capture, frame, reference) {
        out.push((resource, access));
    }
}

fn copy_location_resource(location: &md::TextureCopyLocation) -> ObjectId {
    match location {
        md::TextureCopyLocation::Resource { resource, .. }
        | md::TextureCopyLocation::PlacedFootprint { resource, .. } => *resource,
    }
}

fn command_accesses(
    capture: &Capture,
    frame: u32,
    command: &md::Command,
) -> Vec<(ObjectId, Access)> {
    let mut out = Vec::new();
    match command {
        md::Command::Barrier(barrier) => match barrier {
            md::ResourceBarrier::Transition { resource, .. } => {
                out.push((*resource, Access::State))
            }
            md::ResourceBarrier::Uav {
                resource: Some(resource),
            } => out.push((*resource, Access::State)),
            md::ResourceBarrier::Aliasing { before, after } => {
                out.extend(before.map(|resource| (resource, Access::State)));
                out.extend(after.map(|resource| (resource, Access::State)));
            }
            md::ResourceBarrier::Uav { resource: None } => {}
        },
        md::Command::CopyBufferRegion {
            destination,
            source,
            ..
        }
        | md::Command::CopyResource {
            destination,
            source,
        } => {
            out.push((*source, Access::Read));
            out.push((*destination, Access::Write));
        }
        md::Command::CopyTextureRegion {
            destination,
            source,
            ..
        } => {
            out.push((copy_location_resource(source), Access::Read));
            out.push((copy_location_resource(destination), Access::Write));
        }
        md::Command::SetDescriptorHeaps { heaps } => {
            for heap in heaps {
                out.push((*heap, Access::State));
            }
        }
        md::Command::SetGraphicsRootDescriptorTable { base, .. }
        | md::Command::SetComputeRootDescriptorTable { base, .. } => {
            descriptor_resource_access(capture, frame, *base, Access::Read, &mut out);
        }
        md::Command::SetGraphicsRootBufferView { kind, resource, .. }
        | md::Command::SetComputeRootBufferView { kind, resource, .. } => {
            let access = match kind {
                md::RootBufferViewKind::UnorderedAccess => Access::ReadWrite,
                md::RootBufferViewKind::ConstantBuffer | md::RootBufferViewKind::ShaderResource => {
                    Access::Read
                }
            };
            out.push((*resource, access));
        }
        md::Command::IASetVertexBuffers { views, .. } => {
            out.extend(views.iter().map(|view| (view.resource, Access::Read)));
        }
        md::Command::IASetIndexBuffer { view } => out.push((view.resource, Access::Read)),
        md::Command::OMSetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            for target in render_targets {
                descriptor_resource_access(capture, frame, *target, Access::Write, &mut out);
            }
            if let Some(target) = depth_stencil {
                descriptor_resource_access(capture, frame, *target, Access::Write, &mut out);
            }
        }
        md::Command::ClearDepthStencilView { view, .. }
        | md::Command::ClearRenderTargetView { view, .. } => {
            descriptor_resource_access(capture, frame, *view, Access::Write, &mut out);
        }
        md::Command::ClearUnorderedAccessViewUint {
            gpu_view,
            cpu_view,
            resource,
            ..
        }
        | md::Command::ClearUnorderedAccessViewFloat {
            gpu_view,
            cpu_view,
            resource,
            ..
        } => {
            descriptor_resource_access(capture, frame, *gpu_view, Access::Write, &mut out);
            descriptor_resource_access(capture, frame, *cpu_view, Access::Read, &mut out);
            out.push((*resource, Access::Write));
        }
        md::Command::ResolveSubresource {
            destination,
            source,
            ..
        }
        | md::Command::ResolveSubresourceRegion {
            destination,
            source,
            ..
        } => {
            out.push((*source, Access::Read));
            out.push((*destination, Access::Write));
        }
        md::Command::ExecuteIndirect {
            argument_buffer,
            count_buffer,
            ..
        } => {
            out.push((*argument_buffer, Access::Read));
            if let Some(buffer) = count_buffer {
                out.push((*buffer, Access::Read));
            }
        }
        md::Command::SOSetTargets { targets, .. } => {
            for target in targets {
                out.push((target.buffer, Access::Write));
                out.push((target.filled_size_buffer, Access::Write));
            }
        }
        md::Command::ResolveQueryData { destination, .. } => {
            out.push((*destination, Access::Write));
        }
        md::Command::SetPredication {
            buffer: Some(buffer),
            ..
        } => out.push((*buffer, Access::Read)),
        md::Command::CopyTiles {
            resource, buffer, ..
        } => {
            out.push((*resource, Access::ReadWrite));
            out.push((*buffer, Access::ReadWrite));
        }
        md::Command::EnhancedBarriers { barriers } => {
            for barrier in barriers {
                match barrier {
                    md::EnhancedBarrier::Texture { resource, .. }
                    | md::EnhancedBarrier::Buffer { resource, .. } => {
                        out.push((*resource, Access::State));
                    }
                    md::EnhancedBarrier::Global { .. }
                    | md::EnhancedBarrier::DescriptorHeap { .. } => {}
                }
            }
        }
        md::Command::RSSetShadingRateImage {
            resource: Some(resource),
        } => out.push((*resource, Access::Read)),
        md::Command::WriteBufferImmediate { values, .. } => {
            out.extend(values.iter().map(|value| (value.resource, Access::Write)));
        }
        md::Command::BuildRaytracingAccelerationStructure { build } => {
            out.push((build.destination.resource, Access::Write));
            if let Some(source) = build.source {
                out.push((source.resource, Access::Read));
            }
            if let Some(scratch) = build.scratch {
                out.push((scratch.resource, Access::ReadWrite));
            }
            for info in &build.postbuild {
                out.push((info.destination.resource, Access::Write));
            }
            match &build.inputs {
                md::AccelerationStructureInputs::TopLevel { instance_descs, .. } => {
                    if let Some(address) = instance_descs {
                        out.push((address.resource, Access::Read));
                    }
                }
                md::AccelerationStructureInputs::BottomLevel { geometries, .. } => {
                    for geometry in geometries {
                        match geometry {
                            md::AccelerationStructureGeometry::Triangles { triangles, .. } => {
                                for address in [triangles.transform, triangles.index_buffer]
                                    .into_iter()
                                    .flatten()
                                {
                                    out.push((address.resource, Access::Read));
                                }
                                if let Some(buffer) = triangles.vertex_buffer {
                                    out.push((buffer.address.resource, Access::Read));
                                }
                            }
                            md::AccelerationStructureGeometry::Aabbs { aabbs, .. } => {
                                if let Some(buffer) = aabbs.aabbs {
                                    out.push((buffer.address.resource, Access::Read));
                                }
                            }
                        }
                    }
                }
            }
        }
        md::Command::EmitRaytracingPostbuildInfo { emit } => {
            out.push((emit.destination.resource, Access::Write));
            out.extend(
                emit.sources
                    .iter()
                    .map(|source| (source.resource, Access::Read)),
            );
        }
        md::Command::CopyRaytracingAccelerationStructure { copy } => {
            out.push((copy.source.resource, Access::Read));
            out.push((copy.destination.resource, Access::Write));
        }
        md::Command::DispatchRays { desc } => {
            for address in [
                desc.ray_generation.map(|range| range.address),
                desc.miss.map(|range| range.address),
                desc.hit_group.map(|range| range.address),
                desc.callable.map(|range| range.address),
            ]
            .into_iter()
            .flatten()
            {
                out.push((address.resource, Access::Read));
            }
        }
        md::Command::SetProgram {
            program:
                md::SetProgram::WorkGraph {
                    backing_memory,
                    node_local_root_arguments_table,
                    ..
                },
        } => {
            if let Some(range) = backing_memory {
                out.push((range.address.resource, Access::ReadWrite));
            }
            if let Some(range) = node_local_root_arguments_table {
                out.push((range.address.resource, Access::Read));
            }
        }
        md::Command::DispatchGraph { input } => match input {
            md::DispatchGraphInput::NodeGpu(address)
            | md::DispatchGraphInput::MultiNodeGpu(address) => {
                out.push((address.resource, Access::Read));
            }
            md::DispatchGraphInput::NodeCpu(_) | md::DispatchGraphInput::MultiNodeCpu(_) => {}
            md::DispatchGraphInput::MlirProgram(bindings) => {
                for binding in bindings {
                    match &binding.value {
                        md::MlirProgramBindingValue::GpuVirtualAddress(range) => {
                            out.push((range.address.resource, Access::ReadWrite));
                        }
                        md::MlirProgramBindingValue::GpuDescriptor(reference) => {
                            descriptor_resource_access(
                                capture,
                                frame,
                                *reference,
                                Access::ReadWrite,
                                &mut out,
                            );
                        }
                        md::MlirProgramBindingValue::Cpu(_) => {}
                    }
                }
            }
        },
        md::Command::BeginRenderPass {
            render_targets,
            depth_stencil,
            ..
        } => {
            for target in render_targets {
                descriptor_resource_access(capture, frame, target.view, Access::Write, &mut out);
                if let md::RenderPassEndingAccess::Resolve(resolve) = &target.ending {
                    out.push((resolve.source, Access::Read));
                    out.push((resolve.destination, Access::Write));
                }
            }
            if let Some(depth) = depth_stencil {
                descriptor_resource_access(capture, frame, depth.view, Access::Write, &mut out);
                for ending in [&depth.depth_ending, &depth.stencil_ending] {
                    if let md::RenderPassEndingAccess::Resolve(resolve) = ending {
                        out.push((resolve.source, Access::Read));
                        out.push((resolve.destination, Access::Write));
                    }
                }
            }
        }
        md::Command::AtomicCopyBuffer {
            destination,
            source,
            dependencies,
            ..
        } => {
            out.push((*source, Access::Read));
            out.push((*destination, Access::Write));
            out.extend(
                dependencies
                    .iter()
                    .map(|dependency| (dependency.resource, Access::Read)),
            );
        }
        md::Command::DiscardResource { resource, .. } => out.push((*resource, Access::Write)),
        md::Command::InitializeMetaCommand { payload, .. }
        | md::Command::ExecuteMetaCommand { payload, .. } => {
            for reference in &payload.references {
                if let md::MetaCommandReference::BufferAddress { address, .. } = reference {
                    out.push((address.resource, Access::ReadWrite));
                }
            }
        }
        md::Command::CopyBufferRegions { regions } => {
            for region in regions {
                out.push((region.source, Access::Read));
                out.push((region.destination, Access::Write));
            }
        }
        md::Command::CopyTextureRegions { copies } => {
            for copy in copies {
                match &copy.desc {
                    md::TextureCopyDesc::TextureToTexture {
                        destination,
                        source,
                        ..
                    } => {
                        out.push((*source, Access::Read));
                        out.push((*destination, Access::Write));
                    }
                    md::TextureCopyDesc::BufferToTexture {
                        buffer, texture, ..
                    } => {
                        out.push((*buffer, Access::Read));
                        out.push((*texture, Access::Write));
                    }
                    md::TextureCopyDesc::TextureToBuffer {
                        buffer, texture, ..
                    } => {
                        out.push((*texture, Access::Read));
                        out.push((*buffer, Access::Write));
                    }
                }
            }
        }
        md::Command::CopyResources { pairs } => {
            for pair in pairs {
                out.push((pair.source, Access::Read));
                out.push((pair.destination, Access::Write));
            }
        }
        md::Command::CopyTilesAsync {
            resource, buffer, ..
        } => {
            out.push((*resource, Access::ReadWrite));
            out.push((*buffer, Access::ReadWrite));
        }
        md::Command::ResolveSubresourceRegionAsync {
            destination,
            source,
            ..
        } => {
            out.push((*source, Access::Read));
            out.push((*destination, Access::Write));
        }
        md::Command::ResolveQueryDataAsync { destination, .. } => {
            out.push((*destination, Access::Write));
        }
        md::Command::ClearTextureSubresources { clears } => {
            out.extend(clears.iter().map(|clear| (clear.texture, Access::Write)));
        }
        md::Command::FillBuffers { fills } => {
            out.extend(fills.iter().map(|fill| (fill.buffer, Access::Write)));
        }
        md::Command::FenceWaitBarrier { barriers, .. }
        | md::Command::FenceSignalBarrier { barriers, .. } => {
            for barrier in barriers {
                match barrier {
                    md::EnhancedBarrier::Texture { resource, .. }
                    | md::EnhancedBarrier::Buffer { resource, .. } => {
                        out.push((*resource, Access::State));
                    }
                    md::EnhancedBarrier::Global { .. }
                    | md::EnhancedBarrier::DescriptorHeap { .. } => {}
                }
            }
        }
        md::Command::LinearAlgebraMatrixConversion { conversions } => {
            for conversion in conversions {
                out.push((conversion.source.resource, Access::Read));
                out.push((conversion.destination.resource, Access::Write));
            }
        }
        md::Command::CopyDescriptors { .. } => {}
        md::Command::ExecuteIndirectRtasOperations { operations, .. } => {
            for operation in operations {
                for (address, access) in operation.addresses() {
                    let access = match access {
                        md::RtAsAccess::Read => Access::Read,
                        md::RtAsAccess::Write => Access::Write,
                        md::RtAsAccess::ReadWrite => Access::ReadWrite,
                    };
                    out.push((address.resource, access));
                }
            }
        }
        md::Command::ClearBoundDepthStencilView { .. }
        | md::Command::ClearBoundRenderTargetViews { .. } => {}
        _ => {}
    }
    out
}

fn frame_commands(capture: &Capture, frame: u32) -> Vec<&md::Command> {
    capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands().collect())
        .unwrap_or_default()
}

pub(crate) fn usage_text(
    capture: &Capture,
    frame: u32,
    resource: ObjectId,
) -> Result<String, Error> {
    let query = query_frame(capture, frame);
    let usage = lampas_query::usage(&query, resource).map_err(|_| Error::MissingResource {
        path: capture.path.clone(),
        resource: resource.raw(),
    })?;
    Ok(crate::query_report::usage_text(&usage))
}

fn descriptor_text(capture: &Capture, frame: u32, reference: md::DescriptorRef) -> String {
    match descriptor_resource(capture, frame, reference) {
        Some(resource) => format!(
            "{}:{}(resource {})",
            reference.heap.raw(),
            reference.index,
            resource.raw()
        ),
        None => format!("{}:{}", reference.heap.raw(), reference.index),
    }
}

pub(crate) fn geometry_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    instance: u32,
    sub: Option<u32>,
    first: u32,
    count: Option<u32>,
) -> Result<String, Error> {
    let input = geometry_input(capture, frame, event)?;
    let contents = geometry_contents(capture, frame, &input, event)?;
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

fn geometry_contents(
    capture: &Capture,
    frame: u32,
    input: &lampas_query::geometry::Input,
    event: u32,
) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
    let buffers = input.ranges();
    let query = query_frame(capture, frame);
    for buffer in &buffers {
        if query.events.iter().any(|candidate| {
            candidate.id < event
                && candidate
                    .accesses
                    .iter()
                    .any(|access| access.resource == *buffer && access.access.is_write())
        }) {
            return Err(Error::Direct3D(FileError::Windows(format!(
                "buffer {} is written before event {event}, so geometry cannot read its value without a replay boundary",
                buffer.raw()
            ))));
        }
    }
    let mut contents = BTreeMap::new();
    for buffer in buffers {
        let data =
            capture
                .content(frame, buffer, ContentStage::Start)
                .ok_or(Error::GeometryQuery(
                    lampas_query::geometry::Error::MissingBufferContent { buffer },
                ))?;
        contents.insert(buffer, data.to_vec());
    }
    Ok(contents)
}

fn geometry_input(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Result<lampas_query::geometry::Input, Error> {
    let commands = frame_commands(capture, frame);
    if event == 0 || event as usize > commands.len() {
        return Err(Error::MissingEvent {
            path: capture.path.clone(),
            event,
        });
    }
    let command = commands[event as usize - 1];
    let state = d3d12_state(capture, frame, event)?;
    if state.state_object.is_some() {
        return Err(Error::Direct3D(FileError::Windows(
            "geometry cannot resolve Direct3D 12 state objects yet".to_owned(),
        )));
    }
    let pipeline_id = state.pipeline.ok_or_else(|| {
        Error::Direct3D(FileError::Windows(format!(
            "event {event} has no graphics pipeline"
        )))
    })?;
    let Some(md::PipelineDesc::Graphics(graphics)) = capture.pipelines.get(&pipeline_id) else {
        return Err(Error::Direct3D(FileError::Windows(format!(
            "event {event} has no graphics pipeline"
        ))));
    };
    let mut next_offset: BTreeMap<u32, u32> = BTreeMap::new();
    let mut attributes = Vec::with_capacity(graphics.input_layout.len());
    for (location, element) in graphics.input_layout.iter().enumerate() {
        let format = PixelFormat::from_dxgi_code(element.format).ok_or_else(|| {
            Error::Direct3D(FileError::Windows(format!(
                "vertex attribute {location} uses Direct3D 12 format 0x{:x}, which geometry cannot decode",
                element.format
            )))
        })?;
        let offset = if element.aligned_byte_offset == u32::MAX {
            *next_offset.entry(element.input_slot).or_insert(0)
        } else {
            element.aligned_byte_offset
        };
        let end = offset.checked_add(format.block().bytes).ok_or_else(|| {
            Error::Direct3D(FileError::Windows(
                "Direct3D 12 input layout offset overflow".to_owned(),
            ))
        })?;
        next_offset.insert(element.input_slot, end);
        attributes.push(lampas_query::geometry::Attribute {
            location: location as u32,
            binding: element.input_slot,
            offset: u64::from(offset),
            format,
        });
    }
    let bindings: Vec<lampas_query::geometry::Binding> = state
        .vertex_buffers
        .iter()
        .map(|(slot, view)| lampas_query::geometry::Binding {
            binding: *slot,
            buffer: view.resource,
            offset: view.offset,
            stride: u64::from(view.stride),
            per_instance: graphics
                .input_layout
                .iter()
                .any(|element| element.input_slot == *slot && element.input_slot_class == 1),
            divisor: graphics
                .input_layout
                .iter()
                .filter(|element| element.input_slot == *slot)
                .map(|element| element.instance_data_step_rate.max(1))
                .max()
                .unwrap_or(1),
        })
        .collect();
    let (indexed, draws, indirect) = match command {
        md::Command::DrawInstanced { .. } => (
            false,
            vec![direct_draw_parameters(command).expect("draw parameters")],
            false,
        ),
        md::Command::DrawIndexedInstanced { .. } => (
            true,
            vec![direct_draw_parameters(command).expect("draw parameters")],
            false,
        ),
        md::Command::ExecuteIndirect {
            command_signature,
            max_command_count,
            argument_buffer,
            argument_buffer_offset,
            count_buffer,
            ..
        } => {
            if count_buffer.is_some() {
                return Err(Error::Direct3D(FileError::Windows(
                    "Direct3D 12 execute-indirect geometry does not support count buffers yet"
                        .to_owned(),
                )));
            }
            let signature = capture
                .command_signatures
                .get(command_signature)
                .ok_or_else(|| {
                    Error::Direct3D(FileError::Windows(format!(
                        "Direct3D 12 command signature {} is missing",
                        command_signature.raw()
                    )))
                })?;
            let (argument_kind, offset) = draw_argument(signature)?;
            let stride = u64::from(signature.byte_stride);
            if stride == 0 {
                return Err(Error::Direct3D(FileError::Windows(
                    "Direct3D 12 command signature has zero byte stride".to_owned(),
                )));
            }
            let query = query_frame(capture, frame);
            if query.events.iter().any(|candidate| {
                candidate.id < event
                    && candidate.accesses.iter().any(|access| {
                        access.resource == *argument_buffer && access.access.is_write()
                    })
            }) {
                return Err(Error::Direct3D(FileError::Windows(format!(
                    "buffer {} is written before event {event}, so geometry cannot read its value without a replay boundary",
                    argument_buffer.raw()
                ))));
            }
            let data = capture
                .content(frame, *argument_buffer, ContentStage::Start)
                .ok_or(Error::GeometryQuery(
                    lampas_query::geometry::Error::MissingBufferContent {
                        buffer: *argument_buffer,
                    },
                ))?;
            let mut draws = Vec::with_capacity(*max_command_count as usize);
            for sub in 0..*max_command_count {
                let start = argument_buffer_offset
                    .checked_add(u64::from(sub) * stride)
                    .and_then(|value| value.checked_add(offset))
                    .ok_or_else(|| {
                        Error::Direct3D(FileError::Windows(
                            "Direct3D 12 indirect draw offset overflow".to_owned(),
                        ))
                    })?;
                let size = match argument_kind {
                    DrawArgument::Draw => 16u64,
                    DrawArgument::DrawIndexed => 20,
                };
                let end = start.checked_add(size).ok_or_else(|| {
                    Error::Direct3D(FileError::Windows(
                        "Direct3D 12 indirect draw offset overflow".to_owned(),
                    ))
                })?;
                let bytes = data.get(start as usize..end as usize).ok_or_else(|| {
                    Error::Direct3D(FileError::Windows(format!(
                        "Direct3D 12 indirect draw {sub} reads outside argument buffer {}",
                        argument_buffer.raw()
                    )))
                })?;
                let word = |index: usize| -> u32 {
                    u32::from_le_bytes(
                        bytes[index * 4..index * 4 + 4]
                            .try_into()
                            .expect("four bytes"),
                    )
                };
                let mut parameters = match argument_kind {
                    DrawArgument::Draw => {
                        DrawParameters::direct(word(0), 0, word(1), word(2), 0, 0, word(3))
                    }
                    DrawArgument::DrawIndexed => DrawParameters::direct(
                        0,
                        word(0),
                        word(1),
                        0,
                        word(2),
                        word(3) as i32,
                        word(4),
                    ),
                };
                parameters.sub = sub;
                draws.push(parameters);
            }
            (
                matches!(argument_kind, DrawArgument::DrawIndexed),
                draws,
                true,
            )
        }
        _ => {
            return Err(Error::Direct3D(FileError::Windows(format!(
                "event {event} is not a draw"
            ))));
        }
    };
    let index = if indexed {
        let view = state.index_buffer.ok_or(Error::GeometryQuery(
            lampas_query::geometry::Error::MissingIndexBuffer { event },
        ))?;
        let format = match view.format {
            57 | 18 => lampas_query::geometry::IndexFormat::U16,
            42 | 19 => lampas_query::geometry::IndexFormat::U32,
            62 | 17 => lampas_query::geometry::IndexFormat::U8,
            code => {
                return Err(Error::GeometryQuery(
                    lampas_query::geometry::Error::UnsupportedIndexType { event, bytes: code },
                ));
            }
        };
        Some(lampas_query::geometry::IndexBinding {
            buffer: view.resource,
            offset: view.offset,
            format,
        })
    } else {
        None
    };
    let restart = if indexed && graphics.ib_strip_cut_value != 0 {
        Some(if graphics.ib_strip_cut_value == 1 {
            0xffff
        } else {
            0xffff_ffff
        })
    } else {
        None
    };
    Ok(lampas_query::geometry::Input {
        event,
        label: crate::direct3d::command_description(command),
        indexed,
        indirect,
        draws,
        attributes,
        bindings,
        index,
        restart,
    })
}

#[derive(Clone, Copy)]
enum DrawArgument {
    Draw,
    DrawIndexed,
}

fn draw_argument(signature: &md::CommandSignature) -> Result<(DrawArgument, u64), Error> {
    let mut offset = 0u64;
    let mut found = None;
    for argument in &signature.arguments {
        let size = match argument {
            md::IndirectArgument::Draw => {
                if found.is_none() {
                    found = Some((DrawArgument::Draw, offset));
                }
                16
            }
            md::IndirectArgument::DrawIndexed => {
                if found.is_none() {
                    found = Some((DrawArgument::DrawIndexed, offset));
                }
                20
            }
            md::IndirectArgument::Dispatch => 12,
            md::IndirectArgument::VertexBuffer { .. } => {
                return Err(Error::Direct3D(FileError::Windows(
                    "Direct3D 12 geometry does not support indirect vertex buffer arguments yet"
                        .to_owned(),
                )));
            }
            md::IndirectArgument::IndexBuffer => {
                return Err(Error::Direct3D(FileError::Windows(
                    "Direct3D 12 geometry does not support indirect index buffer arguments yet"
                        .to_owned(),
                )));
            }
            md::IndirectArgument::Constant { count, .. } => u64::from(*count) * 4,
            md::IndirectArgument::ConstantBufferView { .. }
            | md::IndirectArgument::ShaderResourceView { .. }
            | md::IndirectArgument::UnorderedAccessView { .. } => 8,
            md::IndirectArgument::DispatchMesh => 12,
            md::IndirectArgument::IncrementingConstant { .. } => 4,
            md::IndirectArgument::DispatchRays => {
                return Err(Error::Direct3D(FileError::Windows(
                    "Direct3D 12 geometry does not support dispatch-rays command signatures"
                        .to_owned(),
                )));
            }
        };
        offset = offset.checked_add(size).ok_or_else(|| {
            Error::Direct3D(FileError::Windows(
                "Direct3D 12 command signature size overflow".to_owned(),
            ))
        })?;
    }
    found.ok_or_else(|| {
        Error::Direct3D(FileError::Windows(
            "Direct3D 12 command signature issues no draw".to_owned(),
        ))
    })
}

struct D3d12State {
    pipeline: Option<ObjectId>,
    state_object: Option<ObjectId>,
    graphics_root: Option<ObjectId>,
    compute_root: Option<ObjectId>,
    heaps: Vec<ObjectId>,
    render_targets: Vec<md::DescriptorRef>,
    depth_stencil: Option<md::DescriptorRef>,
    vertex_buffers: BTreeMap<u32, md::VertexBufferView>,
    index_buffer: Option<md::IndexBufferView>,
    topology: Option<u32>,
    viewport_count: usize,
    scissor_count: usize,
    stencil_ref: u32,
    blend_factor: Option<[f32; 4]>,
}

fn d3d12_state(capture: &Capture, frame: u32, event: u32) -> Result<D3d12State, Error> {
    let commands = frame_commands(capture, frame);
    if event == 0 || event as usize > commands.len() {
        return Err(Error::MissingEvent {
            path: capture.path.clone(),
            event,
        });
    }
    let mut state = D3d12State {
        pipeline: None,
        state_object: None,
        graphics_root: None,
        compute_root: None,
        heaps: Vec::new(),
        render_targets: Vec::new(),
        depth_stencil: None,
        vertex_buffers: BTreeMap::new(),
        index_buffer: None,
        topology: None,
        viewport_count: 0,
        scissor_count: 0,
        stencil_ref: 0,
        blend_factor: None,
    };
    for command in commands.iter().take(event as usize) {
        match command {
            md::Command::SetPipelineState { pipeline: value } => {
                state.pipeline = *value;
                state.state_object = None;
            }
            md::Command::ClearState { pipeline: value } => {
                state.pipeline = *value;
                state.state_object = None;
            }
            md::Command::SetStateObject {
                state_object: value,
            } => {
                state.state_object = *value;
                state.pipeline = None;
            }
            md::Command::SetGraphicsRootSignature { root_signature } => {
                state.graphics_root = *root_signature;
            }
            md::Command::SetComputeRootSignature { root_signature } => {
                state.compute_root = *root_signature;
            }
            md::Command::SetDescriptorHeaps { heaps: values } => state.heaps = values.clone(),
            md::Command::OMSetRenderTargets {
                render_targets: targets,
                depth_stencil: depth,
            } => {
                state.render_targets = targets.clone();
                state.depth_stencil = *depth;
            }
            md::Command::IASetVertexBuffers { start_slot, views } => {
                if views.is_empty() {
                    state.vertex_buffers.retain(|slot, _| *slot < *start_slot);
                } else {
                    for (offset, view) in views.iter().enumerate() {
                        state
                            .vertex_buffers
                            .insert(*start_slot + offset as u32, *view);
                    }
                }
            }
            md::Command::IASetIndexBuffer { view } => state.index_buffer = Some(*view),
            md::Command::IASetPrimitiveTopology { topology: value } => {
                state.topology = Some(*value)
            }
            md::Command::RSSetViewports { viewports } => state.viewport_count = viewports.len(),
            md::Command::RSSetScissorRects { rects } => state.scissor_count = rects.len(),
            md::Command::OMSetStencilRef { value } => state.stencil_ref = *value,
            md::Command::OMSetBlendFactor { factor } => state.blend_factor = Some(*factor),
            _ => {}
        }
    }
    Ok(state)
}

pub(crate) fn draw_text(capture: &Capture, frame: u32, event: u32) -> Result<String, Error> {
    let state = d3d12_state(capture, frame, event)?;
    let command = frame_commands(capture, frame)[event as usize - 1];
    let mut report =
        lampas_query::DrawReport::new(frame, event, crate::direct3d::command_description(command));
    report.pipeline = state.pipeline;
    if let Some(id) = state.pipeline
        && let Some(desc) = capture.pipelines.get(&id)
    {
        match desc {
            md::PipelineDesc::Graphics(graphics) => {
                let root = graphics
                    .root_signature
                    .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                report.pipeline_kind = Some("pipeline-graphics".to_owned());
                report.pipeline_detail = Some(format!(
                    "vs={} ps={} ds={} hs={} gs={} root={root} topology={} fill={} cull={} depth={}/{}/{} blend={} samples={}x{} rtvs={} dsv={:#x} inputs={} flags={:#x} nodeMask={}",
                    graphics.vs.len(),
                    graphics.ps.len(),
                    graphics.ds.len(),
                    graphics.hs.len(),
                    graphics.gs.len(),
                    graphics.primitive_topology_type,
                    graphics.rasterizer_state.fill_mode,
                    graphics.rasterizer_state.cull_mode,
                    u8::from(graphics.depth_stencil_state.depth_enable),
                    graphics.depth_stencil_state.depth_write_mask,
                    graphics.depth_stencil_state.depth_func,
                    graphics
                        .blend_state
                        .render_targets
                        .iter()
                        .filter(|target| target.blend_enable)
                        .count(),
                    graphics.sample_count,
                    graphics.sample_quality,
                    graphics.num_render_targets,
                    graphics.dsv_format,
                    graphics.input_layout.len(),
                    graphics.flags,
                    graphics.node_mask
                ));
            }
            md::PipelineDesc::Compute(compute) => {
                let root = compute
                    .root_signature
                    .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                report.pipeline_kind = Some("pipeline-compute".to_owned());
                report.pipeline_detail = Some(format!(
                    "cs={} root={root} flags={:#x} nodeMask={}",
                    compute.cs.len(),
                    compute.flags,
                    compute.node_mask
                ));
            }
            md::PipelineDesc::Stream(stream) => {
                let mut stages = Vec::new();
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::VertexShader(bytes) => {
                            stages.push(format!("vs={}", bytes.len()));
                        }
                        md::PipelineSubobject::PixelShader(bytes) => {
                            stages.push(format!("ps={}", bytes.len()));
                        }
                        md::PipelineSubobject::DomainShader(bytes) => {
                            stages.push(format!("ds={}", bytes.len()));
                        }
                        md::PipelineSubobject::HullShader(bytes) => {
                            stages.push(format!("hs={}", bytes.len()));
                        }
                        md::PipelineSubobject::GeometryShader(bytes) => {
                            stages.push(format!("gs={}", bytes.len()));
                        }
                        md::PipelineSubobject::ComputeShader(bytes) => {
                            stages.push(format!("cs={}", bytes.len()));
                        }
                        md::PipelineSubobject::AmplificationShader(bytes) => {
                            stages.push(format!("as={}", bytes.len()));
                        }
                        md::PipelineSubobject::MeshShader(bytes) => {
                            stages.push(format!("ms={}", bytes.len()));
                        }
                        _ => {}
                    }
                }
                report.pipeline_kind = Some("pipeline-stream".to_owned());
                report.pipeline_detail = Some(stages.join(" "));
            }
        }
    }
    report.state_object = state.state_object;
    report.facts.push(format!(
        "graphics-root {} compute-root {}",
        state
            .graphics_root
            .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
        state
            .compute_root
            .map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
    ));
    let heap_list: Vec<String> = state
        .heaps
        .iter()
        .map(|heap| heap.raw().to_string())
        .collect();
    report
        .facts
        .push(format!("descriptor-heaps {}", heap_list.join(",")));
    report.render_targets = state
        .render_targets
        .iter()
        .map(|target| AttachmentReport {
            label: descriptor_text(capture, frame, *target),
            resource: descriptor_resource(capture, frame, *target),
        })
        .collect();
    report.depth = state.depth_stencil.map(|target| AttachmentReport {
        label: descriptor_text(capture, frame, target),
        resource: descriptor_resource(capture, frame, target),
    });
    report.topology = state.topology;
    report.viewports = state.viewport_count;
    report.scissors = state.scissor_count;
    report.stencil_ref = state.stencil_ref;
    report.blend_factor = state.blend_factor;
    report.index_buffer = state.index_buffer.map(|buffer| IndexStream {
        resource: buffer.resource,
        offset: buffer.offset,
        format: buffer.format,
    });
    for (slot, view) in &state.vertex_buffers {
        report.vertex_buffers.push(VertexStream {
            binding: *slot,
            resource: view.resource,
            offset: view.offset,
            size: Some(u64::from(view.size)),
            stride: u64::from(view.stride),
        });
    }
    let resources = crate::direct3d::command_resources(capture, frame, command);
    let unique: BTreeSet<u32> = resources.iter().map(|resource| resource.raw()).collect();
    report.resources = unique.into_iter().map(ObjectId::from_raw).collect();
    Ok(crate::query_report::draw_text(&report))
}

struct ShaderEntry<'a> {
    file_stem: String,
    owner: String,
    stage: &'static str,
    bytes: &'a [u8],
    detail: String,
}

fn push_shader<'a>(
    entries: &mut Vec<ShaderEntry<'a>>,
    id: ObjectId,
    stage: &'static str,
    bytes: &'a [u8],
) {
    if !bytes.is_empty() {
        entries.push(ShaderEntry {
            file_stem: format!("pipeline-{}-{stage}", id.raw()),
            owner: format!("pipeline:{}", id.raw()),
            stage,
            bytes,
            detail: "-".to_owned(),
        });
    }
}

fn shader_entries(capture: &Capture) -> Vec<ShaderEntry<'_>> {
    let mut entries = Vec::new();
    for (id, pipeline) in &capture.pipelines {
        match pipeline {
            md::PipelineDesc::Graphics(graphics) => {
                push_shader(&mut entries, *id, "vs", &graphics.vs);
                push_shader(&mut entries, *id, "ps", &graphics.ps);
                push_shader(&mut entries, *id, "ds", &graphics.ds);
                push_shader(&mut entries, *id, "hs", &graphics.hs);
                push_shader(&mut entries, *id, "gs", &graphics.gs);
            }
            md::PipelineDesc::Compute(compute) => {
                push_shader(&mut entries, *id, "cs", &compute.cs);
            }
            md::PipelineDesc::Stream(stream) => {
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::VertexShader(bytes) => {
                            push_shader(&mut entries, *id, "vs", bytes);
                        }
                        md::PipelineSubobject::PixelShader(bytes) => {
                            push_shader(&mut entries, *id, "ps", bytes);
                        }
                        md::PipelineSubobject::DomainShader(bytes) => {
                            push_shader(&mut entries, *id, "ds", bytes);
                        }
                        md::PipelineSubobject::HullShader(bytes) => {
                            push_shader(&mut entries, *id, "hs", bytes);
                        }
                        md::PipelineSubobject::GeometryShader(bytes) => {
                            push_shader(&mut entries, *id, "gs", bytes);
                        }
                        md::PipelineSubobject::ComputeShader(bytes) => {
                            push_shader(&mut entries, *id, "cs", bytes);
                        }
                        md::PipelineSubobject::AmplificationShader(bytes) => {
                            push_shader(&mut entries, *id, "as", bytes);
                        }
                        md::PipelineSubobject::MeshShader(bytes) => {
                            push_shader(&mut entries, *id, "ms", bytes);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    for (id, state_object) in &capture.state_objects {
        let mut library_index = 0usize;
        for subobject in &state_object.desc.subobjects {
            if let md::StateSubobject::DxilLibrary { library, exports } = subobject
                && !library.is_empty()
            {
                let detail = if exports.is_empty() {
                    "-".to_owned()
                } else {
                    exports
                        .iter()
                        .map(|export| export.name.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                };
                entries.push(ShaderEntry {
                    file_stem: format!("state-{}-library-{library_index}", id.raw()),
                    owner: format!("state:{}", id.raw()),
                    stage: "library",
                    bytes: library,
                    detail,
                });
                library_index += 1;
            }
        }
    }
    entries
}

pub(crate) fn shaders_text(
    capture: &Capture,
    dump: Option<&Path>,
    disassemble: Option<&Path>,
    force: bool,
) -> Result<String, Error> {
    use std::fmt::Write as _;
    let entries = shader_entries(capture);
    let mut out = String::from("owner stage bytes detail\n");
    for entry in &entries {
        let _ = writeln!(
            out,
            "{} {} {} {}",
            entry.owner,
            entry.stage,
            entry.bytes.len(),
            entry.detail
        );
    }
    let _ = writeln!(out, "shaders {}", entries.len());
    if let Some(directory) = dump {
        std::fs::create_dir_all(directory)?;
        let mut written = 0usize;
        for entry in &entries {
            let path = directory.join(format!("{}.dxil", entry.file_stem));
            crate::content::write_file(&path, entry.bytes, force)?;
            written += 1;
        }
        eprintln!("dxil {} files={written}", directory.display());
    }
    if let Some(directory) = disassemble {
        std::fs::create_dir_all(directory)?;
        let mut written = 0usize;
        for entry in &entries {
            let text =
                lampas_direct3d::windows::disassemble_dxil(entry.bytes).map_err(|message| {
                    Error::Direct3D(FileError::Windows(format!(
                        "{} shader disassembly failed: {message}",
                        entry.file_stem
                    )))
                })?;
            let path = directory.join(format!("{}.dxilasm", entry.file_stem));
            crate::content::write_file(&path, text.as_bytes(), force)?;
            written += 1;
        }
        eprintln!("dxilasm {} files={written}", directory.display());
    }
    Ok(out)
}

pub(crate) fn history_text(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspectArg,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    let aspect: ImageAspect = aspect.into();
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
    let mut history = match lampas_query::history(&query, request, None, None) {
        Ok(history) => history,
        Err(error) => return Err(map_history_error(error, &capture.path, resource, aspect)),
    };
    let selection = Selection {
        mip_level: mip,
        array_layer: layer,
        sample: 0,
        aspect: Some(crate::content::AspectChoice::Aspect(aspect)),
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
        let comparison = lampas_direct3d::windows::replay(capture, frame, false, true)?;
        if let Some(validation) = comparison.validation {
            use std::fmt::Write as _;
            let _ = writeln!(out, "validation errors {}", validation.errors);
            for message in &validation.messages {
                let _ = writeln!(out, "validation {message}");
            }
            if validation.errors > 0 {
                return Err(Error::Direct3DValidation {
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
    path: &Path,
    resource: ObjectId,
    aspect: ImageAspect,
) -> Error {
    match error {
        QueryError::MissingResource(_) => Error::MissingResource {
            path: path.to_path_buf(),
            resource: resource.raw(),
        },
        QueryError::NotImage(_) => Error::Direct3D(FileError::Windows(format!(
            "Direct3D 12 resource {} is a buffer and has no pixels",
            resource.raw()
        ))),
        QueryError::UnreadableFormat { image, format } => {
            Error::Direct3D(FileError::Windows(format!(
                "Direct3D 12 resource {} uses format {format}, which pixel history cannot read",
                image.raw()
            )))
        }
        QueryError::MissingSubresource { image, mip, layer } => Error::MissingSubresource {
            id: image.raw(),
            mip,
            layer,
        },
        QueryError::PixelOutside {
            extent, mip, x, y, ..
        } => Error::Direct3D(FileError::Windows(format!(
            "pixel {x},{y} is outside {}x{} mip {mip}",
            extent[0], extent[1]
        ))),
        QueryError::MissingAspect { image, aspect: _ } => Error::MissingSubresourceAspect {
            id: image.raw(),
            mip: 0,
            layer: 0,
            aspect: aspect.name(),
        },
    }
}

pub(crate) fn pipelines(capture: &Capture) -> Vec<PipelineInfo> {
    let mut pipelines = Vec::new();
    for (id, pipeline) in &capture.pipelines {
        match pipeline {
            md::PipelineDesc::Graphics(graphics) => {
                let root = graphics
                    .root_signature
                    .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                let channels = graphics
                    .blend_state
                    .render_targets
                    .iter()
                    .filter(|target| target.blend_enable)
                    .count();
                pipelines.push(PipelineInfo {
                    id: *id,
                    kind: "graphics".to_owned(),
                    fields: vec![
                        ("vs".to_owned(), graphics.vs.len().to_string()),
                        ("ps".to_owned(), graphics.ps.len().to_string()),
                        ("ds".to_owned(), graphics.ds.len().to_string()),
                        ("hs".to_owned(), graphics.hs.len().to_string()),
                        ("gs".to_owned(), graphics.gs.len().to_string()),
                        ("root".to_owned(), root),
                        (
                            "topology".to_owned(),
                            graphics.primitive_topology_type.to_string(),
                        ),
                        (
                            "fill".to_owned(),
                            graphics.rasterizer_state.fill_mode.to_string(),
                        ),
                        (
                            "cull".to_owned(),
                            graphics.rasterizer_state.cull_mode.to_string(),
                        ),
                        (
                            "depth".to_owned(),
                            format!(
                                "{}/{}/{}",
                                u8::from(graphics.depth_stencil_state.depth_enable),
                                graphics.depth_stencil_state.depth_write_mask,
                                graphics.depth_stencil_state.depth_func
                            ),
                        ),
                        ("blendTargets".to_owned(), channels.to_string()),
                        (
                            "samples".to_owned(),
                            format!("{}x{}", graphics.sample_count, graphics.sample_quality),
                        ),
                        ("rtvs".to_owned(), graphics.num_render_targets.to_string()),
                        ("dsv".to_owned(), format!("0x{:x}", graphics.dsv_format)),
                        ("inputs".to_owned(), graphics.input_layout.len().to_string()),
                        (
                            "so".to_owned(),
                            format!(
                                "{}/{}",
                                graphics.stream_output.entries.len(),
                                graphics.stream_output.buffer_strides.len()
                            ),
                        ),
                        ("flags".to_owned(), format!("{:#x}", graphics.flags)),
                        ("nodeMask".to_owned(), graphics.node_mask.to_string()),
                    ],
                });
            }
            md::PipelineDesc::Compute(compute) => {
                let root = compute
                    .root_signature
                    .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                pipelines.push(PipelineInfo {
                    id: *id,
                    kind: "compute".to_owned(),
                    fields: vec![
                        ("cs".to_owned(), compute.cs.len().to_string()),
                        ("root".to_owned(), root),
                        ("flags".to_owned(), format!("{:#x}", compute.flags)),
                        ("nodeMask".to_owned(), compute.node_mask.to_string()),
                    ],
                });
            }
            md::PipelineDesc::Stream(stream) => {
                let mut fields = Vec::new();
                let mut root = "none".to_owned();
                let mut flags = 0u32;
                let mut node_mask = 0u32;
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::RootSignature { root_signature } => {
                            root = root_signature
                                .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                        }
                        md::PipelineSubobject::VertexShader(bytes) => {
                            fields.push(("vs".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::PixelShader(bytes) => {
                            fields.push(("ps".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::DomainShader(bytes) => {
                            fields.push(("ds".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::HullShader(bytes) => {
                            fields.push(("hs".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::GeometryShader(bytes) => {
                            fields.push(("gs".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::ComputeShader(bytes) => {
                            fields.push(("cs".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::AmplificationShader(bytes) => {
                            fields.push(("as".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::MeshShader(bytes) => {
                            fields.push(("ms".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::Flags(value) => flags = *value,
                        md::PipelineSubobject::NodeMask(value) => node_mask = *value,
                        _ => {}
                    }
                }
                fields.push(("root".to_owned(), root));
                fields.push(("flags".to_owned(), format!("{flags:#x}")));
                fields.push(("nodeMask".to_owned(), node_mask.to_string()));
                pipelines.push(PipelineInfo {
                    id: *id,
                    kind: "stream".to_owned(),
                    fields,
                });
            }
        }
    }
    pipelines
}

pub(crate) fn submissions(capture: &Capture, frame: u32) -> Vec<SubmissionInfo> {
    let mut rows = Vec::new();
    let Some(entry) = capture.frames.get(&frame) else {
        return rows;
    };
    for (index, submission) in entry.submissions.iter().enumerate() {
        let sequence = index as u64 + 1;
        let row = match submission {
            md::Submission::Execute { queue, commands } => SubmissionInfo {
                sequence,
                kind: "execute".to_owned(),
                queue: queue.raw().to_string(),
                detail: format!("commands {}", commands.len()),
            },
            md::Submission::Signal {
                queue,
                fence,
                value,
            } => SubmissionInfo {
                sequence,
                kind: "signal".to_owned(),
                queue: queue.raw().to_string(),
                detail: format!("fence {} value {value}", fence.raw()),
            },
            md::Submission::Wait {
                queue,
                fence,
                value,
            } => SubmissionInfo {
                sequence,
                kind: "wait".to_owned(),
                queue: queue.raw().to_string(),
                detail: format!("fence {} value {value}", fence.raw()),
            },
            md::Submission::Marker { queue, marker } => SubmissionInfo {
                sequence,
                kind: match marker.kind {
                    md::MarkerKind::Set => "marker",
                    md::MarkerKind::Begin => "marker-begin",
                    md::MarkerKind::End => "marker-end",
                }
                .to_owned(),
                queue: queue.raw().to_string(),
                detail: format!("metadata {} bytes {}", marker.metadata, marker.data.len()),
            },
            md::Submission::UpdateTileMappings { queue, update } => SubmissionInfo {
                sequence,
                kind: "update-tile-mappings".to_owned(),
                queue: queue.raw().to_string(),
                detail: format!(
                    "resource {} regions {} ranges {}",
                    update.resource.raw(),
                    update.regions.len(),
                    update.ranges.len()
                ),
            },
            md::Submission::CopyTileMappings { queue, copy } => SubmissionInfo {
                sequence,
                kind: "copy-tile-mappings".to_owned(),
                queue: queue.raw().to_string(),
                detail: format!(
                    "{} -> {} tiles {}",
                    copy.source.raw(),
                    copy.destination.raw(),
                    copy.region_size.num_tiles
                ),
            },
            md::Submission::HostWrite {
                resource,
                offset,
                data,
            } => SubmissionInfo {
                sequence,
                kind: "host-write".to_owned(),
                queue: "host".to_owned(),
                detail: format!("{}@{offset} bytes {}", resource.raw(), data.len()),
            },
        };
        rows.push(row);
    }
    if let Some(present) = entry.present {
        rows.push(SubmissionInfo {
            sequence: entry.submissions.len() as u64 + 1,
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

pub(crate) fn timing(capture: &Capture, frame: u32) -> Option<TimingInfo> {
    let entry = capture.frames.get(&frame)?;
    let mut query_queues: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    let mut events = Vec::new();
    let mut event = 0usize;
    for submission in &entry.submissions {
        let md::Submission::Execute { queue, commands } = submission else {
            continue;
        };
        for command in commands {
            event += 1;
            match command {
                md::Command::BeginQuery {
                    heap,
                    query_type,
                    index,
                }
                | md::Command::EndQuery {
                    heap,
                    query_type,
                    index,
                } => {
                    query_queues.insert(*heap, *queue);
                    if *query_type == 2 {
                        events.push((event, *heap, *query_type, *index));
                    }
                }
                _ => {}
            }
        }
    }
    if entry.query_results.is_empty() {
        return None;
    }
    let fallback_frequency = capture
        .queues
        .values()
        .map(|queue| queue.timestamp_frequency)
        .find(|frequency| *frequency != 0)
        .unwrap_or(1);
    let mut samples = Vec::new();
    for (event, heap, _, index) in &events {
        let Some(result) = entry.query_results.get(heap) else {
            continue;
        };
        let counters = result.counters.max(1) as usize;
        let Some(ticks) = result.values.get(*index as usize * counters).copied() else {
            continue;
        };
        let frequency = query_queues
            .get(heap)
            .and_then(|queue| capture.queues.get(queue))
            .map(|queue| queue.timestamp_frequency)
            .filter(|frequency| *frequency != 0)
            .unwrap_or(fallback_frequency);
        let nanoseconds = if frequency == 0 {
            0.0
        } else {
            ticks as f64 * 1_000_000_000.0 / frequency as f64
        };
        samples.push(TimestampSample {
            event: *event as u32,
            heap: *heap,
            query: *index,
            ticks,
            nanoseconds,
        });
    }
    let timestamp_frequency = query_queues
        .iter()
        .filter_map(|(heap, queue)| {
            query_queues.get(heap)?;
            capture
                .queues
                .get(queue)
                .map(|queue| queue.timestamp_frequency)
        })
        .find(|frequency| *frequency != 0)
        .unwrap_or(fallback_frequency);
    let queries = entry
        .query_results
        .iter()
        .map(|(heap, result)| QueryValues {
            heap: *heap,
            query_type: result.query_type,
            counters: result.counters,
            values: result.values.clone(),
        })
        .collect();
    Some(TimingInfo {
        timestamp_frequency,
        samples,
        queries,
    })
}

pub(crate) fn pipelines_text(capture: &Capture) -> String {
    crate::query_report::pipelines_text(&pipelines(capture))
}

pub(crate) fn submissions_text(capture: &Capture, frame: u32) -> String {
    crate::query_report::submissions_text(&submissions(capture, frame))
}

pub(crate) fn timing_text(capture: &Capture, frame: u32) -> String {
    crate::query_report::timing_text(timing(capture, frame).as_ref())
}

pub(crate) fn profile_text(profile: &Profile) -> String {
    use std::fmt::Write as _;
    let mut out = format!("profile frame {}\n", profile.frame);
    for phase in &profile.phases {
        let _ = writeln!(
            out,
            "phase {} {}",
            phase.name,
            crate::format::duration(phase.nanos)
        );
    }
    let _ = writeln!(
        out,
        "total {}",
        crate::format::duration(profile.total_nanos)
    );
    let _ = writeln!(out, "commands {}", profile.commands);
    let _ = writeln!(out, "resources {}", profile.resources);
    let _ = writeln!(out, "submissions {}", profile.submissions);
    if let Some(validation) = &profile.validation {
        let _ = writeln!(out, "validation errors {}", validation.errors);
        for message in &validation.messages {
            let _ = writeln!(out, "validation {message}");
        }
    }
    out
}
