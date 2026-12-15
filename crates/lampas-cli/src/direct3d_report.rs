use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lampas_core::ObjectId;
use lampas_direct3d::file::{Capture, Error as FileError};
use lampas_direct3d::windows::Profile;
use lampas_image::ImageAspect;
use lampas_model::ContentStage;
use lampas_model::direct3d as md;

use crate::content::Selection;
use crate::direct3d::descriptor_resource;
use crate::direct3d_content::sample_pixel;
use crate::{Error, ImageAspectArg};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    Read,
    Write,
    State,
    ReadWrite,
}

impl Access {
    const fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::State => "state",
            Self::ReadWrite => "read-write",
        }
    }

    const fn is_write(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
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

fn writer_kind(command: &md::Command) -> &'static str {
    match command {
        md::Command::DrawInstanced { .. } | md::Command::DrawIndexedInstanced { .. } => "draw",
        md::Command::Dispatch { .. } => "dispatch",
        md::Command::DispatchMesh { .. } => "dispatch-mesh",
        md::Command::DispatchRays { .. } => "dispatch-rays",
        md::Command::DispatchGraph { .. } => "dispatch-graph",
        md::Command::ClearDepthStencilView { .. }
        | md::Command::ClearRenderTargetView { .. }
        | md::Command::ClearUnorderedAccessViewUint { .. }
        | md::Command::ClearUnorderedAccessViewFloat { .. }
        | md::Command::ClearBoundDepthStencilView { .. }
        | md::Command::ClearBoundRenderTargetViews { .. }
        | md::Command::ClearTextureSubresources { .. } => "clear",
        md::Command::CopyBufferRegion { .. }
        | md::Command::CopyResource { .. }
        | md::Command::CopyBufferRegions { .. }
        | md::Command::CopyResources { .. }
        | md::Command::FillBuffers { .. } => "copy",
        md::Command::CopyTextureRegion { .. } | md::Command::CopyTextureRegions { .. } => {
            "copy-texture"
        }
        md::Command::CopyTiles { .. } | md::Command::CopyTilesAsync { .. } => "copy-tiles",
        md::Command::ResolveSubresource { .. } => "resolve",
        md::Command::ResolveSubresourceRegion { .. }
        | md::Command::ResolveSubresourceRegionAsync { .. } => "resolve-region",
        md::Command::ResolveQueryData { .. } | md::Command::ResolveQueryDataAsync { .. } => {
            "resolve-query"
        }
        md::Command::WriteBufferImmediate { .. } => "write-immediate",
        md::Command::ExecuteIndirect { .. } => "execute-indirect",
        md::Command::SOSetTargets { .. } => "stream-output",
        md::Command::BeginRenderPass { .. } | md::Command::EndRenderPass => "render-pass",
        md::Command::AtomicCopyBuffer { .. } => "atomic-copy",
        md::Command::DiscardResource { .. } => "discard",
        md::Command::BuildRaytracingAccelerationStructure { .. } => "build-as",
        md::Command::EmitRaytracingPostbuildInfo { .. } => "emit-postbuild",
        md::Command::CopyRaytracingAccelerationStructure { .. } => "copy-as",
        md::Command::SetProgram { .. } | md::Command::SetStateObject { .. } => "state",
        md::Command::FenceWaitBarrier { .. } | md::Command::FenceSignalBarrier { .. } => "barrier",
        md::Command::LinearAlgebraMatrixConversion { .. } => "convert",
        md::Command::CopyDescriptors { .. } => "copy-descriptors",
        md::Command::ExecuteIndirectRtasOperations { .. } => "rtas",
        _ => "event",
    }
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
    use std::fmt::Write as _;
    let entry = capture
        .resources
        .get(&resource)
        .ok_or(Error::MissingResource {
            path: capture.path.clone(),
            resource: resource.raw(),
        })?;
    let name = if entry.name.is_empty() {
        "-".to_owned()
    } else {
        crate::format::quote(&entry.name)
    };
    let mut out = format!(
        "resource {} {} {}\n",
        resource.raw(),
        entry.resource.kind.kind_name(),
        name
    );
    out.push_str("event access command\n");
    let mut rows = 0usize;
    for (index, command) in frame_commands(capture, frame).iter().enumerate() {
        for (candidate, access) in command_accesses(capture, frame, command) {
            if candidate != resource {
                continue;
            }
            let _ = writeln!(
                out,
                "{} {} {}",
                index + 1,
                access.name(),
                crate::direct3d::command_description(command)
            );
            rows += 1;
        }
    }
    if rows == 0 {
        out.push_str("uses 0\n");
    }
    Ok(out)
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

pub(crate) fn draw_text(capture: &Capture, frame: u32, event: u32) -> Result<String, Error> {
    use std::fmt::Write as _;
    let commands = frame_commands(capture, frame);
    if event == 0 || event as usize > commands.len() {
        return Err(Error::MissingEvent {
            path: capture.path.clone(),
            event,
        });
    }
    let mut pipeline: Option<ObjectId> = None;
    let mut state_object: Option<ObjectId> = None;
    let mut graphics_root: Option<ObjectId> = None;
    let mut compute_root: Option<ObjectId> = None;
    let mut heaps: Vec<ObjectId> = Vec::new();
    let mut render_targets: Vec<md::DescriptorRef> = Vec::new();
    let mut depth_stencil: Option<md::DescriptorRef> = None;
    let mut vertex_buffers: BTreeMap<u32, md::VertexBufferView> = BTreeMap::new();
    let mut index_buffer: Option<md::IndexBufferView> = None;
    let mut topology: Option<u32> = None;
    let mut viewport_count = 0usize;
    let mut scissor_count = 0usize;
    let mut stencil_ref = 0u32;
    let mut blend_factor: Option<[f32; 4]> = None;
    for command in commands.iter().take(event as usize) {
        match command {
            md::Command::SetPipelineState { pipeline: value } => {
                pipeline = *value;
                state_object = None;
            }
            md::Command::ClearState { pipeline: value } => {
                pipeline = *value;
                state_object = None;
            }
            md::Command::SetStateObject {
                state_object: value,
            } => {
                state_object = *value;
                pipeline = None;
            }
            md::Command::SetGraphicsRootSignature { root_signature } => {
                graphics_root = *root_signature;
            }
            md::Command::SetComputeRootSignature { root_signature } => {
                compute_root = *root_signature;
            }
            md::Command::SetDescriptorHeaps { heaps: values } => heaps = values.clone(),
            md::Command::OMSetRenderTargets {
                render_targets: targets,
                depth_stencil: depth,
            } => {
                render_targets = targets.clone();
                depth_stencil = *depth;
            }
            md::Command::IASetVertexBuffers { start_slot, views } => {
                if views.is_empty() {
                    vertex_buffers.retain(|slot, _| *slot < *start_slot);
                } else {
                    for (offset, view) in views.iter().enumerate() {
                        vertex_buffers.insert(*start_slot + offset as u32, *view);
                    }
                }
            }
            md::Command::IASetIndexBuffer { view } => index_buffer = Some(*view),
            md::Command::IASetPrimitiveTopology { topology: value } => topology = Some(*value),
            md::Command::RSSetViewports { viewports } => viewport_count = viewports.len(),
            md::Command::RSSetScissorRects { rects } => scissor_count = rects.len(),
            md::Command::OMSetStencilRef { value } => stencil_ref = *value,
            md::Command::OMSetBlendFactor { factor } => blend_factor = Some(*factor),
            _ => {}
        }
    }
    let command = commands[event as usize - 1];
    let mut out = String::new();
    let _ = writeln!(out, "frame {frame} event {event}");
    let _ = writeln!(
        out,
        "command {}",
        crate::direct3d::command_description(command)
    );
    let _ = writeln!(
        out,
        "pipeline {}",
        pipeline.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
    );
    if let Some(id) = pipeline
        && let Some(desc) = capture.pipelines.get(&id)
    {
        match desc {
            md::PipelineDesc::Graphics(graphics) => {
                let root = graphics
                    .root_signature
                    .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                let _ = writeln!(
                    out,
                    "pipeline-graphics vs={} ps={} ds={} hs={} gs={} root={root} topology={} fill={} cull={} depth={}/{}/{} blend={} samples={}x{} rtvs={} dsv={:#x} inputs={} flags={:#x} nodeMask={}",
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
                );
            }
            md::PipelineDesc::Compute(compute) => {
                let root = compute
                    .root_signature
                    .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                let _ = writeln!(
                    out,
                    "pipeline-compute cs={} root={root} flags={:#x} nodeMask={}",
                    compute.cs.len(),
                    compute.flags,
                    compute.node_mask
                );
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
                let _ = writeln!(out, "pipeline-stream {}", stages.join(" "));
            }
        }
    }
    let _ = writeln!(
        out,
        "state-object {}",
        state_object.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
    );
    let _ = writeln!(
        out,
        "graphics-root {} compute-root {}",
        graphics_root.map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
        compute_root.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
    );
    let heap_list: Vec<String> = heaps.iter().map(|heap| heap.raw().to_string()).collect();
    let _ = writeln!(out, "descriptor-heaps {}", heap_list.join(","));
    let targets: Vec<String> = render_targets
        .iter()
        .map(|target| descriptor_text(capture, frame, *target))
        .collect();
    let depth = depth_stencil.map_or_else(
        || "none".to_owned(),
        |target| descriptor_text(capture, frame, target),
    );
    let _ = writeln!(out, "render-targets {} depth {depth}", targets.join(","));
    let _ = writeln!(
        out,
        "topology {} vertex-buffers {} index-buffer {} viewports {viewport_count} scissors {scissor_count} stencil-ref {stencil_ref}",
        topology.map_or_else(|| "none".to_owned(), |value| value.to_string()),
        vertex_buffers.len(),
        index_buffer.map_or_else(
            || "none".to_owned(),
            |buffer| format!(
                "{}@{} format {}",
                buffer.resource.raw(),
                buffer.offset,
                buffer.format
            )
        )
    );
    if let Some(factor) = blend_factor {
        let _ = writeln!(
            out,
            "blend-factor {} {} {} {}",
            factor[0], factor[1], factor[2], factor[3]
        );
    }
    for (slot, view) in &vertex_buffers {
        let _ = writeln!(
            out,
            "vertex-buffer {} resource {} offset {} size {} stride {}",
            slot,
            view.resource.raw(),
            view.offset,
            view.size,
            view.stride
        );
    }
    let resources = crate::direct3d::command_resources(capture, frame, command);
    let unique: BTreeSet<u32> = resources.iter().map(|resource| resource.raw()).collect();
    let _ = writeln!(
        out,
        "event-resources {}",
        unique
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",")
    );
    Ok(out)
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

fn pixel_text(value: Option<[f32; 4]>, aspect: ImageAspect) -> String {
    let Some(value) = value else {
        return "unknown".to_owned();
    };
    let short = |component: f32| crate::format::short(f64::from(component));
    match aspect {
        ImageAspect::Color => {
            format!(
                "({},{},{},{})",
                short(value[0]),
                short(value[1]),
                short(value[2]),
                short(value[3])
            )
        }
        ImageAspect::Depth => short(value[0]),
        ImageAspect::Stencil => format!("{}", value[0].round() as u32),
        ImageAspect::Plane0 | ImageAspect::Plane1 | ImageAspect::Plane2 => {
            format!("({},{})", short(value[0]), short(value[1]))
        }
    }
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
    use std::fmt::Write as _;
    let aspect: ImageAspect = aspect.into();
    let resource = match id {
        Some(id) => ObjectId::from_raw(id),
        None => capture
            .presented_image(frame)
            .ok_or_else(|| Error::NoPresentedImage(capture.path.clone()))?,
    };
    let entry = capture
        .resources
        .get(&resource)
        .ok_or(Error::MissingResource {
            path: capture.path.clone(),
            resource: resource.raw(),
        })?;
    let md::ResourceKind::Texture(texture) = &entry.resource.kind else {
        return Err(Error::Direct3D(FileError::Windows(format!(
            "Direct3D 12 resource {} is a buffer and has no pixels",
            resource.raw()
        ))));
    };
    let format_name = entry.resource.pixel_format().map_or_else(
        || format!("0x{:x}", texture.format),
        |format| format.name().to_owned(),
    );
    let base_extent = match texture.dimension {
        md::TextureDimension::Texture3D => [
            texture.width as u32,
            texture.height,
            u32::from(texture.depth_or_array_size),
        ],
        md::TextureDimension::Texture1D | md::TextureDimension::Texture2D => {
            [texture.width as u32, texture.height, 1]
        }
    };
    let extent = lampas_image::mip_extent(base_extent, mip);
    if x >= extent[0] || y >= extent[1] {
        return Err(Error::Direct3D(FileError::Windows(format!(
            "pixel {},{} is outside {}x{} mip {}",
            x, y, extent[0], extent[1], mip
        ))));
    }
    let selection = Selection {
        mip_level: mip,
        array_layer: layer,
        sample: 0,
        aspect: Some(crate::content::AspectChoice::Aspect(aspect)),
        depth_slice: None,
    };
    let initial = sample_pixel(
        capture,
        resource,
        ContentStage::Start,
        frame,
        selection,
        x,
        y,
    )?
    .map(|value| pixel_text(Some(value), aspect));
    let end = sample_pixel(capture, resource, ContentStage::End, frame, selection, x, y)?
        .map(|value| pixel_text(Some(value), aspect));
    let commands = frame_commands(capture, frame);
    let writers: Vec<(usize, &md::Command)> = commands
        .iter()
        .enumerate()
        .filter(|(_, command)| {
            command_accesses(capture, frame, command)
                .iter()
                .any(|(candidate, access)| *candidate == resource && access.is_write())
        })
        .map(|(index, command)| (index + 1, *command))
        .collect();
    let limit = events_limit.max(1);
    let truncated = writers.len() > limit;
    let shown = writers.len().min(limit);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "image {} {} {}x{} pixel {x},{y}",
        resource.raw(),
        format_name,
        extent[0],
        extent[1]
    );
    let _ = writeln!(
        out,
        "mip={mip} layer={layer} aspect={} samples={} writers={}",
        aspect.name(),
        entry.resource.sample_count(),
        writers.len()
    );
    let _ = writeln!(out, "initial {}", initial.as_deref().unwrap_or("unknown"));
    for (event, command) in writers.iter().take(shown) {
        let _ = writeln!(
            out,
            "event {event} {} {} changed=- outcome=unprobed",
            writer_kind(command),
            crate::format::quote(&crate::direct3d::command_description(command))
        );
    }
    let _ = writeln!(out, "end {}", end.as_deref().unwrap_or("unknown"));
    let _ = writeln!(out, "firstChange -");
    if truncated {
        out.push_str("truncated 1\n");
    }
    if validate {
        let comparison = lampas_direct3d::windows::replay(capture, frame, false, true)?;
        if let Some(validation) = comparison.validation {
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
