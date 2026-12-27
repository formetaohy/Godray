use godray_core::ObjectId;

use godray_direct3d::file::Capture;
use godray_model::direct3d as md;

fn reference(id: impl std::borrow::Borrow<ObjectId>) -> String {
    crate::adapter::format::reference(*id.borrow())
}

pub fn descriptor_resource(
    capture: &Capture,
    frame: u32,
    reference: md::DescriptorRef,
) -> Option<ObjectId> {
    capture
        .descriptors
        .get(&(frame, reference))
        .and_then(descriptor_resource_id)
}

pub fn descriptor_resource_id(descriptor: &md::Descriptor) -> Option<ObjectId> {
    match descriptor {
        md::Descriptor::ConstantBufferView { buffer, .. } => *buffer,
        md::Descriptor::ShaderResourceView { resource, desc } => {
            resource.or_else(|| match desc.as_ref().map(|desc| &desc.dimension) {
                Some(md::SrvDimension::AccelerationStructure {
                    location: Some(location),
                }) => Some(location.resource),
                _ => None,
            })
        }
        md::Descriptor::UnorderedAccessView { resource, .. }
        | md::Descriptor::RenderTargetView { resource, .. }
        | md::Descriptor::DepthStencilView { resource, .. } => *resource,
        md::Descriptor::Sampler(_) => None,
        md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, .. } => *resource,
    }
}

pub fn command_resources(capture: &Capture, frame: u32, command: &md::Command) -> Vec<ObjectId> {
    let mut references = md::CommandReferences::default();
    md::collect_command_references(command, &mut references);
    let mut out = Vec::new();
    for reference in references.into_references() {
        match reference {
            md::CommandReference::Resource(resource) => out.push(resource),
            md::CommandReference::Descriptor(reference) => {
                if let Some(resource) = descriptor_resource(capture, frame, reference) {
                    out.push(resource);
                }
            }
        }
    }
    out
}
fn format_f32(value: f32) -> String {
    crate::adapter::format::short(f64::from(value))
}

fn describe_barrier(barrier: &md::ResourceBarrier) -> String {
    match barrier {
        md::ResourceBarrier::Transition {
            resource,
            subresource,
            before,
            after,
            ..
        } => {
            if *subresource == 0 || *subresource == u32::MAX {
                format!("barrier {} {before:#x} -> {after:#x}", reference(resource))
            } else {
                format!(
                    "barrier {}#{} {before:#x} -> {after:#x}",
                    reference(resource),
                    subresource
                )
            }
        }
        md::ResourceBarrier::Uav { resource } => match resource {
            Some(resource) => format!("barrier-uav {}", reference(resource)),
            None => "barrier-uav global".to_owned(),
        },
        md::ResourceBarrier::Aliasing { before, after } => format!(
            "barrier-aliasing {} -> {}",
            before.map_or_else(|| "global".to_owned(), reference),
            after.map_or_else(|| "global".to_owned(), reference)
        ),
    }
}

fn describe_enhanced_barrier(barrier: &md::EnhancedBarrier) -> String {
    match barrier {
        md::EnhancedBarrier::Global {
            sync_before,
            sync_after,
            access_before,
            access_after,
        } => format!(
            "global sync {sync_before:#x}->{sync_after:#x} access {access_before:#x}->{access_after:#x}"
        ),
        md::EnhancedBarrier::Texture {
            resource,
            range,
            sync_before,
            sync_after,
            access_before,
            access_after,
            layout_before,
            layout_after,
            flags,
        } => format!(
            "texture {} mip {}x{} layer {}x{} plane {}x{} layout {layout_before:#x}->{layout_after:#x} sync {sync_before:#x}->{sync_after:#x} access {access_before:#x}->{access_after:#x} flags {flags:#x}",
            reference(resource),
            range.index_or_first_mip,
            range.num_mip_levels,
            range.first_array_slice,
            range.num_array_slices,
            range.first_plane,
            range.num_planes
        ),
        md::EnhancedBarrier::Buffer {
            resource,
            offset,
            size,
            sync_before,
            sync_after,
            access_before,
            access_after,
        } => format!(
            "buffer {}@{offset}+{size} sync {sync_before:#x}->{sync_after:#x} access {access_before:#x}->{access_after:#x}",
            reference(resource)
        ),
        md::EnhancedBarrier::DescriptorHeap {
            descriptor,
            num_descriptors,
            sync_before,
            sync_after,
            access_before,
            access_after,
        } => format!(
            "descriptor-heap {}:{} count {num_descriptors} sync {sync_before:#x}->{sync_after:#x} access {access_before:#x}->{access_after:#x}",
            reference(descriptor.heap),
            descriptor.index
        ),
    }
}

fn describe_copy_location(location: &md::TextureCopyLocation) -> String {
    match location {
        md::TextureCopyLocation::Resource {
            resource,
            subresource,
        } => format!("{}#{}", reference(resource), subresource),
        md::TextureCopyLocation::PlacedFootprint {
            resource, offset, ..
        } => format!("{}@{}", reference(resource), offset),
    }
}

pub fn command_description(command: &md::Command) -> String {
    match command {
        md::Command::CopyBufferRegion {
            destination,
            destination_offset,
            source,
            source_offset,
            size,
        } => format!(
            "copy {}@{} -> {}@{} bytes {size}",
            reference(source),
            source_offset,
            reference(destination),
            destination_offset
        ),
        md::Command::Barrier(barrier) => describe_barrier(barrier),
        md::Command::CopyTextureRegion {
            destination,
            source,
            ..
        } => format!(
            "copy-texture {} -> {}",
            describe_copy_location(source),
            describe_copy_location(destination)
        ),
        md::Command::CopyResource {
            destination,
            source,
        } => format!(
            "copy-resource {} -> {}",
            reference(source),
            reference(destination)
        ),
        md::Command::SetPipelineState { pipeline } => format!(
            "pipeline {}",
            pipeline.map_or_else(|| "none".to_owned(), reference)
        ),
        md::Command::SetDescriptorHeaps { heaps } => {
            let list: Vec<String> = heaps.iter().map(reference).collect();
            format!("heaps {}", list.join(","))
        }
        md::Command::SetGraphicsRootSignature { root_signature } => format!(
            "graphics-root-signature {}",
            root_signature.map_or_else(|| "none".to_owned(), reference)
        ),
        md::Command::SetComputeRootSignature { root_signature } => format!(
            "compute-root-signature {}",
            root_signature.map_or_else(|| "none".to_owned(), reference)
        ),
        md::Command::SetGraphicsRootDescriptorTable {
            root_parameter,
            base,
        }
        | md::Command::SetComputeRootDescriptorTable {
            root_parameter,
            base,
        } => {
            let kind = if matches!(command, md::Command::SetGraphicsRootDescriptorTable { .. }) {
                "graphics"
            } else {
                "compute"
            };
            format!(
                "{kind}-table root {root_parameter} {}:{}",
                reference(base.heap),
                base.index
            )
        }
        md::Command::SetGraphicsRoot32BitConstant {
            root_parameter,
            value,
            offset,
        }
        | md::Command::SetComputeRoot32BitConstant {
            root_parameter,
            value,
            offset,
        } => {
            let kind = if matches!(command, md::Command::SetGraphicsRoot32BitConstant { .. }) {
                "graphics"
            } else {
                "compute"
            };
            format!("{kind}-constant root {root_parameter} offset {offset} value {value:#x}")
        }
        md::Command::SetGraphicsRoot32BitConstants {
            root_parameter,
            values,
            offset,
        }
        | md::Command::SetComputeRoot32BitConstants {
            root_parameter,
            values,
            offset,
        } => {
            let kind = if matches!(command, md::Command::SetGraphicsRoot32BitConstants { .. }) {
                "graphics"
            } else {
                "compute"
            };
            format!(
                "{kind}-constants root {root_parameter} offset {offset} count {}",
                values.len()
            )
        }
        md::Command::SetGraphicsRootBufferView {
            root_parameter,
            kind,
            resource,
            offset,
        }
        | md::Command::SetComputeRootBufferView {
            root_parameter,
            kind,
            resource,
            offset,
        } => {
            let stage = if matches!(command, md::Command::SetGraphicsRootBufferView { .. }) {
                "graphics"
            } else {
                "compute"
            };
            let kind = match kind {
                md::RootBufferViewKind::ConstantBuffer => "cbv",
                md::RootBufferViewKind::ShaderResource => "srv",
                md::RootBufferViewKind::UnorderedAccess => "uav",
            };
            format!(
                "{stage}-{kind} root {root_parameter} {}@{}",
                if resource.is_none() {
                    "null".to_owned()
                } else {
                    reference(resource)
                },
                offset
            )
        }
        md::Command::IASetPrimitiveTopology { topology } => format!("topology {topology}"),
        md::Command::IASetVertexBuffers { start_slot, views } => {
            format!("vertex-buffers slot {start_slot} count {}", views.len())
        }
        md::Command::IASetIndexBuffer { view } => match view {
            Some(view) => format!(
                "index-buffer {}@{} format {}",
                reference(view.resource),
                view.offset,
                view.format
            ),
            None => "index-buffer none".to_owned(),
        },
        md::Command::RSSetViewports { viewports } => format!("viewports {}", viewports.len()),
        md::Command::RSSetScissorRects { rects } => format!("scissor-rects {}", rects.len()),
        md::Command::OMSetBlendFactor { factor } => format!(
            "blend-factor {} {} {} {}",
            factor[0], factor[1], factor[2], factor[3]
        ),
        md::Command::OMSetStencilRef { value } => format!("stencil-ref {value}"),
        md::Command::OMSetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            let targets: Vec<String> = render_targets
                .iter()
                .map(|target| format!("{}:{}", reference(target.heap), target.index))
                .collect();
            let depth = depth_stencil
                .map(|target| format!("{}:{}", reference(target.heap), target.index))
                .unwrap_or_else(|| "none".to_owned());
            format!("render-targets {} depth {depth}", targets.join(","))
        }
        md::Command::ClearDepthStencilView {
            view,
            flags,
            depth,
            stencil,
            rects,
        } => format!(
            "clear-depth-stencil {}:{} flags {flags:#x} depth {depth} stencil {stencil} rects {}",
            reference(view.heap),
            view.index,
            rects.len()
        ),
        md::Command::ClearRenderTargetView { view, color, rects } => format!(
            "clear-render-target {}:{} color {} {} {} {} rects {}",
            reference(view.heap),
            view.index,
            color[0],
            color[1],
            color[2],
            color[3],
            rects.len()
        ),
        md::Command::ClearUnorderedAccessViewUint {
            gpu_view,
            cpu_view,
            resource,
            rects,
            ..
        }
        | md::Command::ClearUnorderedAccessViewFloat {
            gpu_view,
            cpu_view,
            resource,
            rects,
            ..
        } => {
            let kind = if matches!(command, md::Command::ClearUnorderedAccessViewUint { .. }) {
                "uint"
            } else {
                "float"
            };
            format!(
                "clear-uav-{kind} {}:{} {}:{} {} rects {}",
                reference(gpu_view.heap),
                gpu_view.index,
                reference(cpu_view.heap),
                cpu_view.index,
                reference(resource),
                rects.len()
            )
        }
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex_location,
            start_instance_location,
        } => format!(
            "draw vertices {vertex_count_per_instance} instances {instance_count} first {start_vertex_location} first-instance {start_instance_location}"
        ),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index_location,
            base_vertex_location,
            start_instance_location,
        } => format!(
            "draw-indexed indices {index_count_per_instance} instances {instance_count} first-index {start_index_location} base-vertex {base_vertex_location} first-instance {start_instance_location}"
        ),
        md::Command::Dispatch { x, y, z } => format!("dispatch {x} {y} {z}"),
        md::Command::ResolveSubresource {
            destination,
            destination_subresource,
            source,
            source_subresource,
            format,
        } => format!(
            "resolve-subresource {}:{} -> {}:{} format 0x{format:x}",
            reference(source),
            source_subresource,
            reference(destination),
            destination_subresource
        ),
        md::Command::ExecuteIndirect {
            command_signature,
            max_command_count,
            argument_buffer,
            argument_buffer_offset,
            count_buffer,
            count_buffer_offset,
        } => {
            let count = count_buffer.map_or_else(
                || "cpu".to_owned(),
                |buffer| format!("{}@{}", reference(buffer), count_buffer_offset),
            );
            format!(
                "execute-indirect signature {} max {max_command_count} args {}@{} count {count}",
                reference(command_signature),
                reference(argument_buffer),
                argument_buffer_offset
            )
        }
        md::Command::SOSetTargets {
            start_slot,
            targets,
        } => format!("so-targets slot {start_slot} count {}", targets.len()),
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
            let kind = if matches!(command, md::Command::BeginQuery { .. }) {
                "begin-query"
            } else {
                "end-query"
            };
            format!(
                "{kind} heap {} type {query_type} index {index}",
                reference(heap)
            )
        }
        md::Command::ResolveQueryData {
            heap,
            query_type,
            start_index,
            query_count,
            destination,
            destination_offset,
        } => format!(
            "resolve-query heap {} type {query_type} start {start_index} count {query_count} -> {}@{}",
            reference(heap),
            reference(destination),
            destination_offset
        ),
        md::Command::SetPredication {
            buffer,
            offset,
            operation,
        } => {
            let buffer = buffer.map_or_else(
                || "none".to_owned(),
                |buffer| format!("{}@{}", reference(buffer), offset),
            );
            format!("predication {buffer} op {operation}")
        }
        md::Command::Marker(marker) => super::marker::marker_description(marker),
        md::Command::CopyTiles {
            resource,
            buffer,
            buffer_offset,
            ..
        } => format!(
            "copy-tiles {} -> {}@{}",
            reference(resource),
            reference(buffer),
            buffer_offset
        ),
        md::Command::ClearState { pipeline } => format!(
            "clear-state pipeline {}",
            pipeline.map_or_else(|| "none".to_owned(), reference)
        ),
        md::Command::EnhancedBarriers { barriers } => match barriers.as_slice() {
            [barrier] => format!("barriers 1 {}", describe_enhanced_barrier(barrier)),
            _ => {
                let mut globals = 0usize;
                let mut buffers = 0usize;
                let mut textures = 0usize;
                let mut heaps = 0usize;
                for barrier in barriers {
                    match barrier {
                        md::EnhancedBarrier::Global { .. } => globals += 1,
                        md::EnhancedBarrier::Buffer { .. } => buffers += 1,
                        md::EnhancedBarrier::Texture { .. } => textures += 1,
                        md::EnhancedBarrier::DescriptorHeap { .. } => heaps += 1,
                    }
                }
                format!(
                    "barriers {} global={globals} buffer={buffers} texture={textures} descriptor_heap={heaps}",
                    barriers.len()
                )
            }
        },
        md::Command::OMSetDepthBounds {
            min_depth,
            max_depth,
        } => format!(
            "depth-bounds {} {}",
            format_f32(*min_depth),
            format_f32(*max_depth)
        ),
        md::Command::SetSamplePositions {
            samples_per_pixel,
            pixels,
            positions,
        } => format!(
            "sample-positions samples {samples_per_pixel} pixels {pixels} count {}",
            positions.len()
        ),
        md::Command::ResolveSubresourceRegion {
            destination,
            destination_subresource,
            destination_x,
            destination_y,
            source,
            source_subresource,
            format,
            resolve_mode,
            ..
        } => format!(
            "resolve-region {}:{}@{},{} -> {}:{} format 0x{format:x} mode {resolve_mode}",
            reference(source),
            source_subresource,
            destination_x,
            destination_y,
            reference(destination),
            destination_subresource
        ),
        md::Command::SetViewInstanceMask { mask } => format!("view-instance-mask {mask:#x}"),
        md::Command::RSSetShadingRate { base, combiners } => match combiners {
            Some(values) => format!(
                "shading-rate base {base} combiners {} {}",
                values[0], values[1]
            ),
            None => format!("shading-rate base {base} combiners none"),
        },
        md::Command::RSSetShadingRateImage { resource } => format!(
            "shading-rate-image {}",
            resource.map_or_else(|| "none".to_owned(), reference)
        ),
        md::Command::DispatchMesh { x, y, z } => format!("dispatch-mesh {x} {y} {z}"),
        md::Command::WriteBufferImmediate { values, modes } => {
            let items: Vec<String> = values
                .iter()
                .map(|value| {
                    format!(
                        "{}@{}={:#x}",
                        reference(value.resource),
                        value.offset,
                        value.value
                    )
                })
                .collect();
            format!(
                "write-buffer-immediate count {} modes {} values {}",
                values.len(),
                modes.len(),
                items.join(",")
            )
        }
        md::Command::OMSetFrontAndBackStencilRef { front, back } => {
            format!("stencil-ref-front-back {front} {back}")
        }
        md::Command::RSSetDepthBias {
            depth_bias,
            depth_bias_clamp,
            slope_scaled_depth_bias,
        } => format!(
            "depth-bias {} {} {}",
            format_f32(*depth_bias),
            format_f32(*depth_bias_clamp),
            format_f32(*slope_scaled_depth_bias)
        ),
        md::Command::IASetIndexBufferStripCutValue { value } => {
            format!("index-strip-cut {value}")
        }
        md::Command::SetStateObject { state_object } => format!(
            "set-state-object {}",
            state_object.map_or_else(|| "none".to_owned(), reference)
        ),
        md::Command::BuildRaytracingAccelerationStructure { build } => match &build.inputs {
            md::AccelerationStructureInputs::TopLevel {
                num_descs,
                instance_descs,
                flags,
                ..
            } => format!(
                "build-as top descs {num_descs} flags {flags:#x} instances {} -> {}@{} postbuild {}",
                instance_descs.map_or_else(
                    || "none".to_owned(),
                    |address| format!("{}@{}", reference(address.resource), address.offset)
                ),
                reference(build.destination.resource),
                build.destination.offset,
                build.postbuild.len()
            ),
            md::AccelerationStructureInputs::BottomLevel {
                geometries, flags, ..
            } => format!(
                "build-as bottom geometries {} flags {flags:#x} -> {}@{} postbuild {}",
                geometries.len(),
                reference(build.destination.resource),
                build.destination.offset,
                build.postbuild.len()
            ),
            md::AccelerationStructureInputs::OpacityMicromapArray {
                flags,
                histogram,
                input_buffer,
                per_omm_descs,
            } => format!(
                "build-as omm histogram {} flags {flags:#x} input {} descs {} -> {}@{} postbuild {}",
                histogram.len(),
                input_buffer.map_or_else(
                    || "none".to_owned(),
                    |address| format!("{}@{}", reference(address.resource), address.offset)
                ),
                per_omm_descs.map_or_else(
                    || "none".to_owned(),
                    |buffer| format!(
                        "{}@{}:{}",
                        reference(buffer.address.resource),
                        buffer.address.offset,
                        buffer.stride
                    )
                ),
                reference(build.destination.resource),
                build.destination.offset,
                build.postbuild.len()
            ),
        },
        md::Command::EmitRaytracingPostbuildInfo { emit } => format!(
            "emit-postbuild type {} -> {}@{} sources {}",
            emit.info_type,
            reference(emit.destination.resource),
            emit.destination.offset,
            emit.sources.len()
        ),
        md::Command::CopyRaytracingAccelerationStructure { copy } => format!(
            "copy-as {}@{} -> {}@{} mode {}",
            reference(copy.source.resource),
            copy.source.offset,
            reference(copy.destination.resource),
            copy.destination.offset,
            copy.mode
        ),
        md::Command::DispatchRays { desc } => format!(
            "dispatch-rays {}x{}x{} raygen {} miss {} hit-group {} callable {}",
            desc.width,
            desc.height,
            desc.depth,
            desc.ray_generation.is_some(),
            desc.miss.is_some(),
            desc.hit_group.is_some(),
            desc.callable.is_some()
        ),
        md::Command::SetProgram { program } => match program {
            md::SetProgram::GenericPipeline { .. } => "set-program generic".to_owned(),
            md::SetProgram::RaytracingPipeline { .. } => "set-program raytracing".to_owned(),
            md::SetProgram::WorkGraph {
                flags,
                backing_memory,
                node_local_root_arguments_table,
                ..
            } => format!(
                "set-program work-graph flags {flags:#x} backing {} node-table {}",
                backing_memory.is_some(),
                node_local_root_arguments_table.is_some()
            ),
            md::SetProgram::MlirProgram { flags, .. } => {
                format!("set-program mlir flags {flags:#x}")
            }
        },
        md::Command::DispatchGraph { input } => match input {
            md::DispatchGraphInput::NodeCpu(node) => format!(
                "dispatch-graph node-cpu entrypoint {} records {}",
                node.entrypoint_index, node.num_records
            ),
            md::DispatchGraphInput::NodeGpu(address) => format!(
                "dispatch-graph node-gpu {}@{}",
                reference(address.resource),
                address.offset
            ),
            md::DispatchGraphInput::MultiNodeCpu(nodes) => {
                format!("dispatch-graph multi-node-cpu nodes {}", nodes.len())
            }
            md::DispatchGraphInput::MultiNodeGpu(address) => format!(
                "dispatch-graph multi-node-gpu {}@{}",
                reference(address.resource),
                address.offset
            ),
            md::DispatchGraphInput::MlirProgram(bindings) => {
                format!("dispatch-graph mlir bindings {}", bindings.len())
            }
        },
        md::Command::BeginRenderPass {
            render_targets,
            depth_stencil,
            flags,
        } => format!(
            "begin-render-pass targets {} depth {} flags {flags:#x}",
            render_targets.len(),
            depth_stencil.as_ref().map_or_else(
                || "none".to_owned(),
                |depth| format!("{}:{}", reference(depth.view.heap), depth.view.index)
            )
        ),
        md::Command::EndRenderPass => "end-render-pass".to_owned(),
        md::Command::AtomicCopyBuffer {
            destination,
            destination_offset,
            source,
            source_offset,
            dependencies,
            wide,
        } => format!(
            "atomic-copy{} {}@{} -> {}@{} deps {}",
            if *wide { "-u64" } else { "" },
            reference(source),
            source_offset,
            reference(destination),
            destination_offset,
            dependencies.len()
        ),
        md::Command::DiscardResource { resource, region } => match region {
            Some(region) => format!(
                "discard {} subresources {}..{} rects {}",
                reference(resource),
                region.first_subresource,
                region
                    .first_subresource
                    .saturating_add(region.num_subresources),
                region.rects.len()
            ),
            None => format!("discard {}", reference(resource)),
        },
        md::Command::InitializeMetaCommand {
            meta_command,
            payload,
        } => format!(
            "initialize-meta-command {} bytes {} refs {}",
            reference(meta_command),
            payload.data.len(),
            payload.references.len()
        ),
        md::Command::ExecuteMetaCommand {
            meta_command,
            payload,
        } => format!(
            "execute-meta-command {} bytes {} refs {}",
            reference(meta_command),
            payload.data.len(),
            payload.references.len()
        ),
        md::Command::CopyBufferRegions { regions } => {
            format!("copy-buffer-regions count {}", regions.len())
        }
        md::Command::CopyTextureRegions { copies } => {
            format!("copy-texture-regions count {}", copies.len())
        }
        md::Command::CopyResources { pairs } => format!("copy-resources count {}", pairs.len()),
        md::Command::CopyTilesAsync {
            resource, buffer, ..
        } => format!(
            "copy-tiles-async {} -> {}",
            reference(resource),
            reference(buffer)
        ),
        md::Command::ResolveSubresourceRegionAsync {
            destination,
            destination_subresource,
            source,
            source_subresource,
            format,
            resolve_mode,
            ..
        } => format!(
            "resolve-region-async {}:{} -> {}:{} format 0x{format:x} mode {resolve_mode}",
            reference(source),
            source_subresource,
            reference(destination),
            destination_subresource
        ),
        md::Command::ResolveQueryDataAsync {
            heap,
            query_type,
            start_index,
            query_count,
            destination,
            destination_offset,
        } => format!(
            "resolve-query-async heap {} type {query_type} start {start_index} count {query_count} -> {}@{}",
            reference(heap),
            reference(destination),
            destination_offset
        ),
        md::Command::ClearBoundDepthStencilView {
            flags,
            depth,
            stencil,
            regions,
        } => format!(
            "clear-bound-depth-stencil flags {flags:#x} depth {depth} stencil {stencil} regions {}",
            regions.len()
        ),
        md::Command::ClearBoundRenderTargetViews { targets } => {
            format!("clear-bound-render-targets count {}", targets.len())
        }
        md::Command::ClearTextureSubresources { clears } => {
            format!("clear-texture-subresources count {}", clears.len())
        }
        md::Command::FillBuffers { fills } => format!("fill-buffers count {}", fills.len()),
        md::Command::FenceWaitBarrier { barriers, fences } => format!(
            "fence-wait-barrier barriers {} fences {}",
            barriers.len(),
            fences.len()
        ),
        md::Command::FenceSignalBarrier {
            barriers,
            fence,
            value,
        } => format!(
            "fence-signal-barrier barriers {} fence {} value {value}",
            barriers.len(),
            reference(fence)
        ),
        md::Command::LinearAlgebraMatrixConversion { conversions } => format!(
            "convert-linalg count {} first {} -> {}",
            conversions.len(),
            conversions.first().map_or_else(
                || "none".to_owned(),
                |item| format!("{}@{}", reference(item.source.resource), item.source.offset)
            ),
            conversions.first().map_or_else(
                || "none".to_owned(),
                |item| format!(
                    "{}@{}",
                    reference(item.destination.resource),
                    item.destination.offset
                )
            )
        ),
        md::Command::DescriptorWrites { writes } => format!(
            "descriptor-writes count {} first {}:{}",
            writes.len(),
            writes.first().map_or_else(
                || "none".to_owned(),
                |write| reference(write.reference.heap)
            ),
            writes.first().map_or(0, |write| write.reference.index)
        ),
        md::Command::CopyDescriptors { heap_type, ranges } => format!(
            "copy-descriptors type {heap_type} ranges {} descriptors {}",
            ranges.len(),
            ranges
                .iter()
                .map(|range| range.num_descriptors)
                .sum::<u32>()
        ),
        md::Command::ExecuteIndirectRtasOperations { operations, flags } => format!(
            "execute-indirect-rtas count {} flags {flags:#x} first {}",
            operations.len(),
            operations.first().map_or_else(
                || "none".to_owned(),
                |operation| format!("{:#x}", operation.inputs.operation_type())
            )
        ),
        md::Command::VideoDecodeFrame {
            decoder,
            output,
            input,
        } => format!(
            "video-decode decoder {} output {}#{} refs {} heaps {} arguments {} histograms {}",
            reference(decoder),
            output.texture.map_or_else(|| "none".to_owned(), reference),
            output.subresource,
            input.reference_frames.len(),
            input.reference_heaps.as_ref().map_or(0, Vec::len),
            input.frame_arguments.len(),
            output.histograms.as_ref().map_or(0, Vec::len)
        ),
        md::Command::VideoProcessFrames {
            processor,
            output,
            inputs,
        } => format!(
            "video-process processor {} inputs {} output {}#{} lut {} field {}",
            reference(processor),
            inputs.len(),
            output.streams[0]
                .texture
                .map_or_else(|| "none".to_owned(), reference),
            output.streams[0].subresource,
            inputs.iter().any(|input| input.lut.is_some()),
            inputs.iter().any(|input| input.field_type != 0)
        ),
        md::Command::VideoEstimateMotion {
            estimator,
            output,
            input,
        } => format!(
            "video-estimate-motion estimator {} input {}#{} reference {}#{} -> heap {}",
            reference(estimator),
            input
                .input_texture
                .map_or_else(|| "none".to_owned(), reference),
            input.input_subresource,
            input
                .reference_texture
                .map_or_else(|| "none".to_owned(), reference),
            input.reference_subresource,
            output
                .motion_vector_heap
                .map_or_else(|| "none".to_owned(), reference)
        ),
        md::Command::VideoResolveMotionVectorHeap { output, input } => format!(
            "video-resolve-motion heap {} {}x{} -> {}@{},{},{}#{}",
            input
                .motion_vector_heap
                .map_or_else(|| "none".to_owned(), reference),
            input.pixel_width,
            input.pixel_height,
            output
                .motion_vector_texture
                .map_or_else(|| "none".to_owned(), reference),
            output.coordinate.x,
            output.coordinate.y,
            output.coordinate.z,
            output.coordinate.subresource
        ),
        md::Command::VideoEncodeFrame {
            encoder,
            heap,
            input,
            output,
        } => format!(
            "video-encode encoder {} heap {} codec {} {}x{} input {}#{} -> bitstream {}@{} metadata {}@{}",
            reference(encoder),
            reference(heap),
            md::encoder_codec_name(input.picture.data.codec()),
            input.sequence.resolution.width,
            input.sequence.resolution.height,
            input
                .input_frame
                .map_or_else(|| "none".to_owned(), reference),
            input.input_subresource,
            output
                .bitstream
                .buffer
                .map_or_else(|| "none".to_owned(), reference),
            output.bitstream.frame_start_offset,
            output
                .output_metadata
                .buffer
                .map_or_else(|| "none".to_owned(), reference),
            output.output_metadata.offset
        ),
        md::Command::VideoEncodeFrame1 {
            encoder,
            heap,
            input,
            output,
        } => {
            let bitstream = match &output.bitstream {
                md::VideoEncoderBitstreamOutput::FullFrame {
                    buffer,
                    frame_start_offset,
                } => format!(
                    "full {}@{frame_start_offset}",
                    buffer.map_or_else(|| "none".to_owned(), reference)
                ),
                md::VideoEncoderBitstreamOutput::Subregions {
                    buffer_mode,
                    subregions,
                } => format!("subregions mode {buffer_mode} count {}", subregions.len()),
            };
            format!(
                "video-encode1 encoder {} heap {} codec {} {}x{} input {}#{} optional {:#x} -> {bitstream} metadata {}@{}",
                reference(encoder),
                reference(heap),
                md::encoder_codec_name(input.picture.data.codec()),
                input.sequence.resolution.width,
                input.sequence.resolution.height,
                input
                    .input_frame
                    .map_or_else(|| "none".to_owned(), reference),
                input.input_subresource,
                input.optional_metadata,
                output
                    .output_metadata
                    .buffer
                    .map_or_else(|| "none".to_owned(), reference),
                output.output_metadata.offset
            )
        }
        md::Command::VideoResolveEncoderOutputMetadata { input, output } => format!(
            "video-resolve-metadata codec {} {}x{} {}@{} -> {}@{}",
            md::encoder_codec_name(input.codec),
            input.resolution.width,
            input.resolution.height,
            input
                .hw_metadata
                .buffer
                .map_or_else(|| "none".to_owned(), reference),
            input.hw_metadata.offset,
            output
                .resolved_layout
                .buffer
                .map_or_else(|| "none".to_owned(), reference),
            output.resolved_layout.offset
        ),
        md::Command::VideoResolveEncoderOutputMetadata1 { input, output } => format!(
            "video-resolve-metadata1 codec {} {}x{} optional {:#x} {}@{} -> {}@{} maps {}/{}/{} psnr {}",
            md::encoder_codec_name(input.codec),
            input.resolution.width,
            input.resolution.height,
            input.optional_metadata,
            input
                .hw_metadata
                .buffer
                .map_or_else(|| "none".to_owned(), reference),
            input.hw_metadata.offset,
            output
                .resolved_layout
                .buffer
                .map_or_else(|| "none".to_owned(), reference),
            output.resolved_layout.offset,
            output
                .output_qp_map
                .map_or_else(|| "none".to_owned(), reference),
            output
                .output_satd_map
                .map_or_else(|| "none".to_owned(), reference),
            output
                .output_bit_allocation_map
                .map_or_else(|| "none".to_owned(), reference),
            output.resolved_frame_psnr.is_some()
        ),
        md::Command::VideoResolveEncoderInputParamLayout { output, input } => format!(
            "video-resolve-input-layout codec {} {}x{} map {} -> {}",
            md::encoder_codec_name(input.session.codec),
            input.session.resolution.width,
            input.session.resolution.height,
            match &input.data {
                md::VideoEncoderInputMapData::QuantizationMatrix { .. } =>
                    "quantization".to_owned(),
                md::VideoEncoderInputMapData::DirtyRegions { .. } => "dirty-regions".to_owned(),
                md::VideoEncoderInputMapData::MotionVectors(map) => {
                    format!("motion-vectors hints {}", map.hints_per_pixel)
                }
            },
            output
                .layout_buffer
                .map_or_else(|| "none".to_owned(), reference)
        ),
        md::Command::VideoInitializeExtensionCommand {
            extension_command,
            parameters,
        } => format!(
            "video-initialize-extension command {} bytes {} refs {}",
            reference(extension_command),
            parameters.data.len(),
            parameters.references.len()
        ),
        md::Command::VideoExecuteExtensionCommand {
            extension_command,
            parameters,
        } => format!(
            "video-execute-extension command {} bytes {} refs {}",
            reference(extension_command),
            parameters.data.len(),
            parameters.references.len()
        ),
        md::Command::VideoSetProtectedSession { session } => format!(
            "video-set-protected-session {}",
            session.map_or_else(|| "none".to_owned(), reference)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_enhanced_barriers_keep_event_labels_concise() {
        let command = md::Command::EnhancedBarriers {
            barriers: vec![
                md::EnhancedBarrier::Global {
                    sync_before: 0,
                    sync_after: 0,
                    access_before: 0,
                    access_after: 0,
                },
                md::EnhancedBarrier::Buffer {
                    resource: ObjectId::from_raw(7),
                    offset: 0,
                    size: 64,
                    sync_before: 0,
                    sync_after: 0,
                    access_before: 0,
                    access_after: 0,
                },
            ],
        };
        assert_eq!(
            command_description(&command),
            "barriers 2 global=1 buffer=1 texture=0 descriptor_heap=0"
        );
    }
}
