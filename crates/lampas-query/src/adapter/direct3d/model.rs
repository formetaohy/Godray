use lampas_core::ObjectId;
use lampas_direct3d::file::Capture;
use lampas_model::direct3d as md;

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
        md::Descriptor::ShaderResourceView { resource, .. }
        | md::Descriptor::UnorderedAccessView { resource, .. }
        | md::Descriptor::RenderTargetView { resource, .. }
        | md::Descriptor::DepthStencilView { resource, .. } => *resource,
        md::Descriptor::Sampler(_) => None,
        md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, .. } => *resource,
    }
}

fn pushed_descriptor_resources(
    capture: &Capture,
    frame: u32,
    reference: md::DescriptorRef,
    out: &mut Vec<ObjectId>,
) {
    if let Some(resource) = descriptor_resource(capture, frame, reference) {
        out.push(resource);
    }
}

pub fn command_resources(capture: &Capture, frame: u32, command: &md::Command) -> Vec<ObjectId> {
    let mut out = Vec::new();
    match command {
        md::Command::CopyBufferRegion {
            destination,
            source,
            ..
        }
        | md::Command::CopyResource {
            destination,
            source,
        } => {
            out.push(*destination);
            out.push(*source);
        }
        md::Command::CopyTextureRegion {
            destination,
            source,
            ..
        } => {
            for location in [destination, source] {
                match location {
                    md::TextureCopyLocation::Resource { resource, .. }
                    | md::TextureCopyLocation::PlacedFootprint { resource, .. } => {
                        out.push(*resource);
                    }
                }
            }
        }
        md::Command::Barrier(barrier) => match barrier {
            md::ResourceBarrier::Transition { resource, .. } => out.push(*resource),
            md::ResourceBarrier::Uav { resource } => {
                if let Some(resource) = resource {
                    out.push(*resource);
                }
            }
            md::ResourceBarrier::Aliasing { before, after } => {
                out.extend(before);
                out.extend(after);
            }
        },
        md::Command::SetGraphicsRootBufferView { resource, .. }
        | md::Command::SetComputeRootBufferView { resource, .. } => {
            if !resource.is_none() {
                out.push(*resource);
            }
        }
        md::Command::IASetVertexBuffers { views, .. } => {
            out.extend(views.iter().map(|view| view.resource));
        }
        md::Command::IASetIndexBuffer { view } => out.push(view.resource),
        md::Command::SetGraphicsRootDescriptorTable { base, .. }
        | md::Command::SetComputeRootDescriptorTable { base, .. } => {
            pushed_descriptor_resources(capture, frame, *base, &mut out);
        }
        md::Command::OMSetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            for target in render_targets {
                pushed_descriptor_resources(capture, frame, *target, &mut out);
            }
            if let Some(target) = depth_stencil {
                pushed_descriptor_resources(capture, frame, *target, &mut out);
            }
        }
        md::Command::ClearDepthStencilView { view, .. }
        | md::Command::ClearRenderTargetView { view, .. } => {
            pushed_descriptor_resources(capture, frame, *view, &mut out);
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
            pushed_descriptor_resources(capture, frame, *gpu_view, &mut out);
            pushed_descriptor_resources(capture, frame, *cpu_view, &mut out);
            out.push(*resource);
        }
        md::Command::ResolveSubresource {
            destination,
            source,
            ..
        } => {
            out.push(*destination);
            out.push(*source);
        }
        md::Command::ExecuteIndirect {
            argument_buffer,
            count_buffer,
            ..
        } => {
            out.push(*argument_buffer);
            if let Some(buffer) = count_buffer {
                out.push(*buffer);
            }
        }
        md::Command::SOSetTargets { targets, .. } => {
            for target in targets {
                out.push(target.buffer);
                out.push(target.filled_size_buffer);
            }
        }
        md::Command::ResolveQueryData { destination, .. } => out.push(*destination),
        md::Command::SetPredication {
            buffer: Some(buffer),
            ..
        } => out.push(*buffer),
        md::Command::CopyTiles {
            resource, buffer, ..
        } => {
            out.push(*resource);
            out.push(*buffer);
        }
        md::Command::EnhancedBarriers { barriers } => {
            for barrier in barriers {
                match barrier {
                    md::EnhancedBarrier::Texture { resource, .. }
                    | md::EnhancedBarrier::Buffer { resource, .. } => out.push(*resource),
                    md::EnhancedBarrier::Global { .. }
                    | md::EnhancedBarrier::DescriptorHeap { .. } => {}
                }
            }
        }
        md::Command::ResolveSubresourceRegion {
            destination,
            source,
            ..
        } => {
            out.push(*destination);
            out.push(*source);
        }
        md::Command::RSSetShadingRateImage {
            resource: Some(resource),
        } => {
            out.push(*resource);
        }
        md::Command::WriteBufferImmediate { values, .. } => {
            out.extend(values.iter().map(|value| value.resource));
        }
        md::Command::BuildRaytracingAccelerationStructure { build } => {
            out.push(build.destination.resource);
            if let Some(source) = build.source {
                out.push(source.resource);
            }
            if let Some(scratch) = build.scratch {
                out.push(scratch.resource);
            }
            for info in &build.postbuild {
                out.push(info.destination.resource);
            }
            match &build.inputs {
                md::AccelerationStructureInputs::TopLevel { instance_descs, .. } => {
                    if let Some(address) = instance_descs {
                        out.push(address.resource);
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
                                    out.push(address.resource);
                                }
                                if let Some(buffer) = triangles.vertex_buffer {
                                    out.push(buffer.address.resource);
                                }
                            }
                            md::AccelerationStructureGeometry::Aabbs { aabbs, .. } => {
                                if let Some(buffer) = aabbs.aabbs {
                                    out.push(buffer.address.resource);
                                }
                            }
                            md::AccelerationStructureGeometry::OmmTriangles {
                                triangles,
                                linkage,
                                ..
                            } => {
                                for address in [triangles.transform, triangles.index_buffer]
                                    .into_iter()
                                    .flatten()
                                {
                                    out.push(address.resource);
                                }
                                if let Some(buffer) = triangles.vertex_buffer {
                                    out.push(buffer.address.resource);
                                }
                                if let Some(buffer) = linkage.index_buffer {
                                    out.push(buffer.address.resource);
                                }
                                if let Some(address) = linkage.array {
                                    out.push(address.resource);
                                }
                            }
                        }
                    }
                }
                md::AccelerationStructureInputs::OpacityMicromapArray {
                    input_buffer,
                    per_omm_descs,
                    ..
                } => {
                    if let Some(address) = input_buffer {
                        out.push(address.resource);
                    }
                    if let Some(buffer) = per_omm_descs {
                        out.push(buffer.address.resource);
                    }
                }
            }
        }
        md::Command::EmitRaytracingPostbuildInfo { emit } => {
            out.push(emit.destination.resource);
            out.extend(emit.sources.iter().map(|source| source.resource));
        }
        md::Command::CopyRaytracingAccelerationStructure { copy } => {
            out.push(copy.destination.resource);
            out.push(copy.source.resource);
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
                out.push(address.resource);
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
                out.push(range.address.resource);
            }
            if let Some(range) = node_local_root_arguments_table {
                out.push(range.address.resource);
            }
        }
        md::Command::DispatchGraph { input } => match input {
            md::DispatchGraphInput::NodeGpu(address)
            | md::DispatchGraphInput::MultiNodeGpu(address) => {
                out.push(address.resource);
            }
            md::DispatchGraphInput::NodeCpu(_) | md::DispatchGraphInput::MultiNodeCpu(_) => {}
            md::DispatchGraphInput::MlirProgram(bindings) => {
                for binding in bindings {
                    match &binding.value {
                        md::MlirProgramBindingValue::GpuVirtualAddress(range) => {
                            out.push(range.address.resource);
                        }
                        md::MlirProgramBindingValue::GpuDescriptor(reference) => {
                            pushed_descriptor_resources(capture, frame, *reference, &mut out);
                        }
                        md::MlirProgramBindingValue::Cpu(_) => {}
                    }
                }
            }
        },
        md::Command::ExecuteIndirectRtasOperations { operations, .. } => {
            for operation in operations {
                for (address, _) in operation.addresses() {
                    out.push(address.resource);
                }
            }
        }
        md::Command::BeginRenderPass {
            render_targets,
            depth_stencil,
            ..
        } => {
            for target in render_targets {
                pushed_descriptor_resources(capture, frame, target.view, &mut out);
                if let md::RenderPassEndingAccess::Resolve(resolve) = &target.ending {
                    out.push(resolve.source);
                    out.push(resolve.destination);
                }
            }
            if let Some(depth) = depth_stencil {
                pushed_descriptor_resources(capture, frame, depth.view, &mut out);
                for ending in [&depth.depth_ending, &depth.stencil_ending] {
                    if let md::RenderPassEndingAccess::Resolve(resolve) = ending {
                        out.push(resolve.source);
                        out.push(resolve.destination);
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
            out.push(*destination);
            out.push(*source);
            out.extend(dependencies.iter().map(|dependency| dependency.resource));
        }
        md::Command::DiscardResource { resource, .. } => out.push(*resource),
        md::Command::InitializeMetaCommand { payload, .. }
        | md::Command::ExecuteMetaCommand { payload, .. } => {
            for reference in &payload.references {
                if let md::MetaCommandReference::BufferAddress { address, .. } = reference {
                    out.push(address.resource);
                }
            }
        }
        md::Command::CopyBufferRegions { regions } => {
            for region in regions {
                out.push(region.destination);
                out.push(region.source);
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
                        out.push(*destination);
                        out.push(*source);
                    }
                    md::TextureCopyDesc::BufferToTexture {
                        buffer, texture, ..
                    }
                    | md::TextureCopyDesc::TextureToBuffer {
                        buffer, texture, ..
                    } => {
                        out.push(*buffer);
                        out.push(*texture);
                    }
                }
            }
        }
        md::Command::CopyResources { pairs } => {
            for pair in pairs {
                out.push(pair.destination);
                out.push(pair.source);
            }
        }
        md::Command::CopyTilesAsync {
            resource, buffer, ..
        } => {
            out.push(*resource);
            out.push(*buffer);
        }
        md::Command::ResolveSubresourceRegionAsync {
            destination,
            source,
            ..
        } => {
            out.push(*destination);
            out.push(*source);
        }
        md::Command::ResolveQueryDataAsync { destination, .. } => out.push(*destination),
        md::Command::ClearTextureSubresources { clears } => {
            out.extend(clears.iter().map(|clear| clear.texture));
        }
        md::Command::FillBuffers { fills } => {
            out.extend(fills.iter().map(|fill| fill.buffer));
        }
        md::Command::FenceWaitBarrier { barriers, .. }
        | md::Command::FenceSignalBarrier { barriers, .. } => {
            for barrier in barriers {
                match barrier {
                    md::EnhancedBarrier::Texture { resource, .. }
                    | md::EnhancedBarrier::Buffer { resource, .. } => out.push(*resource),
                    md::EnhancedBarrier::Global { .. }
                    | md::EnhancedBarrier::DescriptorHeap { .. } => {}
                }
            }
        }
        md::Command::LinearAlgebraMatrixConversion { conversions } => {
            for conversion in conversions {
                out.push(conversion.source.resource);
                out.push(conversion.destination.resource);
            }
        }
        md::Command::VideoDecodeFrame { output, input, .. } => {
            out.extend(
                input
                    .reference_frames
                    .iter()
                    .filter_map(|frame| frame.texture),
            );
            if let Some(buffer) = input.compressed_bitstream.buffer {
                out.push(buffer);
            }
            if let Some(texture) = output.texture {
                out.push(texture);
            }
            if let Some(texture) = output.conversion.reference_texture {
                out.push(texture);
            }
            if let Some(histograms) = &output.histograms {
                out.extend(histograms.iter().filter_map(|histogram| histogram.buffer));
            }
        }
        md::Command::VideoProcessFrames { output, inputs, .. } => {
            for input in inputs {
                for stream in &input.streams {
                    if let Some(texture) = stream.texture {
                        out.push(texture);
                    }
                    for frame in stream.past_frames.iter().chain(stream.future_frames.iter()) {
                        if let Some(texture) = frame.texture {
                            out.push(texture);
                        }
                    }
                }
                if let Some(lut) = &input.lut {
                    out.extend(
                        [
                            lut.transform_1dlut,
                            lut.input_spacing_1dlut,
                            lut.transform_3dlut,
                        ]
                        .into_iter()
                        .flatten(),
                    );
                }
            }
            for stream in &output.streams {
                if let Some(texture) = stream.texture {
                    out.push(texture);
                }
            }
        }
        md::Command::VideoEstimateMotion { input, .. } => {
            if let Some(texture) = input.input_texture {
                out.push(texture);
            }
            if let Some(texture) = input.reference_texture {
                out.push(texture);
            }
        }
        md::Command::VideoResolveMotionVectorHeap { output, .. } => {
            if let Some(texture) = output.motion_vector_texture {
                out.push(texture);
            }
        }
        md::Command::VideoEncodeFrame { input, output, .. } => {
            out.extend(
                input
                    .picture
                    .reference_frames
                    .iter()
                    .filter_map(|frame| frame.texture),
            );
            if let Some(frame) = input.input_frame {
                out.push(frame);
            }
            if let Some(buffer) = output.bitstream.buffer {
                out.push(buffer);
            }
            if let Some(texture) = output.reconstructed_picture.texture {
                out.push(texture);
            }
            if let Some(buffer) = output.output_metadata.buffer {
                out.push(buffer);
            }
        }
        md::Command::VideoEncodeFrame1 { input, output, .. } => {
            push_picture_control1_resources(&input.picture, &mut out);
            if let Some(frame) = input.input_frame {
                out.push(frame);
            }
            match &output.bitstream {
                md::VideoEncoderBitstreamOutput::FullFrame { buffer, .. } => {
                    out.extend(buffer);
                }
                md::VideoEncoderBitstreamOutput::Subregions { subregions, .. } => {
                    for subregion in subregions {
                        out.extend(
                            [subregion.bitstream, subregion.size, subregion.offset_buffer]
                                .into_iter()
                                .flatten(),
                        );
                    }
                }
            }
            if let Some(texture) = output.reconstructed_picture.texture {
                out.push(texture);
            }
            if let Some(picture) = output.frame_analysis_reconstructed_picture
                && let Some(texture) = picture.texture
            {
                out.push(texture);
            }
            if let Some(buffer) = output.output_metadata.buffer {
                out.push(buffer);
            }
        }
        md::Command::VideoResolveEncoderOutputMetadata { input, output } => {
            out.extend(
                [input.hw_metadata.buffer, output.resolved_layout.buffer]
                    .into_iter()
                    .flatten(),
            );
        }
        md::Command::VideoResolveEncoderOutputMetadata1 { input, output } => {
            out.extend(
                [
                    input.hw_metadata.buffer,
                    output.resolved_layout.buffer,
                    output.output_qp_map,
                    output.output_satd_map,
                    output.output_bit_allocation_map,
                    output.resolved_frame_psnr.and_then(|buffer| buffer.buffer),
                    output
                        .resolved_subregions_psnr
                        .and_then(|buffer| buffer.buffer),
                ]
                .into_iter()
                .flatten(),
            );
        }
        md::Command::VideoResolveEncoderInputParamLayout { output, input } => {
            match &input.data {
                md::VideoEncoderInputMapData::QuantizationMatrix { quantization_map } => {
                    out.extend(quantization_map);
                }
                md::VideoEncoderInputMapData::DirtyRegions {
                    dirty_regions_map, ..
                } => {
                    out.extend(dirty_regions_map);
                }
                md::VideoEncoderInputMapData::MotionVectors(map) => {
                    out.extend(map.motion_vector_maps.iter().flatten());
                    out.extend(map.motion_vector_maps_metadata.iter().flatten());
                }
            }
            out.extend(output.layout_buffer);
        }
        md::Command::VideoInitializeExtensionCommand { parameters, .. }
        | md::Command::VideoExecuteExtensionCommand { parameters, .. } => {
            out.extend(
                parameters
                    .references
                    .iter()
                    .map(|reference| reference.resource),
            );
        }
        md::Command::DescriptorWrites { .. }
        | md::Command::CopyDescriptors { .. }
        | md::Command::ClearBoundDepthStencilView { .. }
        | md::Command::ClearBoundRenderTargetViews { .. } => {}
        _ => {}
    }
    out
}

fn push_picture_control1_resources(
    picture: &md::VideoEncoderPictureControl1,
    out: &mut Vec<ObjectId>,
) {
    out.extend(
        picture
            .reference_frames
            .iter()
            .filter_map(|frame| frame.texture),
    );
    if let Some(md::VideoEncoderFrameMotionVectors::Gpu(resource)) = &picture.motion_vectors {
        out.push(*resource);
    }
    if let Some(md::VideoEncoderDirtyRegions::Gpu(resource)) = &picture.dirty_regions {
        out.push(*resource);
    }
    out.extend(picture.quantization_texture_map);
    if let Some(analysis) = &picture.frame_analysis {
        out.extend(analysis.downscaled_frame);
        out.extend(
            analysis
                .downscaled_references
                .iter()
                .filter_map(|frame| frame.texture),
        );
    }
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
                format!("barrier {} {before:#x} -> {after:#x}", resource.raw())
            } else {
                format!(
                    "barrier {}#{} {before:#x} -> {after:#x}",
                    resource.raw(),
                    subresource
                )
            }
        }
        md::ResourceBarrier::Uav { resource } => match resource {
            Some(resource) => format!("barrier-uav {}", resource.raw()),
            None => "barrier-uav global".to_owned(),
        },
        md::ResourceBarrier::Aliasing { before, after } => format!(
            "barrier-aliasing {} -> {}",
            before.map_or_else(|| "global".to_owned(), |id| id.raw().to_string()),
            after.map_or_else(|| "global".to_owned(), |id| id.raw().to_string())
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
            resource.raw(),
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
            resource.raw()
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
            descriptor.heap.raw(),
            descriptor.index
        ),
    }
}

fn describe_copy_location(location: &md::TextureCopyLocation) -> String {
    match location {
        md::TextureCopyLocation::Resource {
            resource,
            subresource,
        } => format!("{}#{}", resource.raw(), subresource),
        md::TextureCopyLocation::PlacedFootprint {
            resource, offset, ..
        } => format!("{}@{}", resource.raw(), offset),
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
            source.raw(),
            source_offset,
            destination.raw(),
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
        } => format!("copy-resource {} -> {}", source.raw(), destination.raw()),
        md::Command::SetPipelineState { pipeline } => format!(
            "pipeline {}",
            pipeline.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetDescriptorHeaps { heaps } => {
            let list: Vec<String> = heaps.iter().map(|heap| heap.raw().to_string()).collect();
            format!("heaps {}", list.join(","))
        }
        md::Command::SetGraphicsRootSignature { root_signature } => format!(
            "graphics-root-signature {}",
            root_signature.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetComputeRootSignature { root_signature } => format!(
            "compute-root-signature {}",
            root_signature.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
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
                base.heap.raw(),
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
                    resource.raw().to_string()
                },
                offset
            )
        }
        md::Command::IASetPrimitiveTopology { topology } => format!("topology {topology}"),
        md::Command::IASetVertexBuffers { start_slot, views } => {
            format!("vertex-buffers slot {start_slot} count {}", views.len())
        }
        md::Command::IASetIndexBuffer { view } => format!(
            "index-buffer {}@{} format {}",
            view.resource.raw(),
            view.offset,
            view.format
        ),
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
                .map(|target| format!("{}:{}", target.heap.raw(), target.index))
                .collect();
            let depth = depth_stencil
                .map(|target| format!("{}:{}", target.heap.raw(), target.index))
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
            view.heap.raw(),
            view.index,
            rects.len()
        ),
        md::Command::ClearRenderTargetView { view, color, rects } => format!(
            "clear-render-target {}:{} color {} {} {} {} rects {}",
            view.heap.raw(),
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
                gpu_view.heap.raw(),
                gpu_view.index,
                cpu_view.heap.raw(),
                cpu_view.index,
                resource.raw(),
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
            source.raw(),
            source_subresource,
            destination.raw(),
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
                |buffer| format!("{}@{}", buffer.raw(), count_buffer_offset),
            );
            format!(
                "execute-indirect signature {} max {max_command_count} args {}@{} count {count}",
                command_signature.raw(),
                argument_buffer.raw(),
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
            format!("{kind} heap {} type {query_type} index {index}", heap.raw())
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
            heap.raw(),
            destination.raw(),
            destination_offset
        ),
        md::Command::SetPredication {
            buffer,
            offset,
            operation,
        } => {
            let buffer = buffer.map_or_else(
                || "none".to_owned(),
                |buffer| format!("{}@{}", buffer.raw(), offset),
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
            resource.raw(),
            buffer.raw(),
            buffer_offset
        ),
        md::Command::ClearState { pipeline } => format!(
            "clear-state pipeline {}",
            pipeline.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::EnhancedBarriers { barriers } => {
            let items: Vec<String> = barriers.iter().map(describe_enhanced_barrier).collect();
            format!("barriers {} {}", items.len(), items.join(";"))
        }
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
            source.raw(),
            source_subresource,
            destination_x,
            destination_y,
            destination.raw(),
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
            resource.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::DispatchMesh { x, y, z } => format!("dispatch-mesh {x} {y} {z}"),
        md::Command::WriteBufferImmediate { values, modes } => {
            let items: Vec<String> = values
                .iter()
                .map(|value| {
                    format!(
                        "{}@{}={:#x}",
                        value.resource.raw(),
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
            state_object.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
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
                    |address| format!("{}@{}", address.resource.raw(), address.offset)
                ),
                build.destination.resource.raw(),
                build.destination.offset,
                build.postbuild.len()
            ),
            md::AccelerationStructureInputs::BottomLevel {
                geometries, flags, ..
            } => format!(
                "build-as bottom geometries {} flags {flags:#x} -> {}@{} postbuild {}",
                geometries.len(),
                build.destination.resource.raw(),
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
                    |address| format!("{}@{}", address.resource.raw(), address.offset)
                ),
                per_omm_descs.map_or_else(
                    || "none".to_owned(),
                    |buffer| format!(
                        "{}@{}:{}",
                        buffer.address.resource.raw(),
                        buffer.address.offset,
                        buffer.stride
                    )
                ),
                build.destination.resource.raw(),
                build.destination.offset,
                build.postbuild.len()
            ),
        },
        md::Command::EmitRaytracingPostbuildInfo { emit } => format!(
            "emit-postbuild type {} -> {}@{} sources {}",
            emit.info_type,
            emit.destination.resource.raw(),
            emit.destination.offset,
            emit.sources.len()
        ),
        md::Command::CopyRaytracingAccelerationStructure { copy } => format!(
            "copy-as {}@{} -> {}@{} mode {}",
            copy.source.resource.raw(),
            copy.source.offset,
            copy.destination.resource.raw(),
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
                address.resource.raw(),
                address.offset
            ),
            md::DispatchGraphInput::MultiNodeCpu(nodes) => {
                format!("dispatch-graph multi-node-cpu nodes {}", nodes.len())
            }
            md::DispatchGraphInput::MultiNodeGpu(address) => format!(
                "dispatch-graph multi-node-gpu {}@{}",
                address.resource.raw(),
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
                |depth| format!("{}:{}", depth.view.heap.raw(), depth.view.index)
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
            source.raw(),
            source_offset,
            destination.raw(),
            destination_offset,
            dependencies.len()
        ),
        md::Command::DiscardResource { resource, region } => match region {
            Some(region) => format!(
                "discard {} subresources {}..{} rects {}",
                resource.raw(),
                region.first_subresource,
                region
                    .first_subresource
                    .saturating_add(region.num_subresources),
                region.rects.len()
            ),
            None => format!("discard {}", resource.raw()),
        },
        md::Command::InitializeMetaCommand {
            meta_command,
            payload,
        } => format!(
            "initialize-meta-command {} bytes {} refs {}",
            meta_command.raw(),
            payload.data.len(),
            payload.references.len()
        ),
        md::Command::ExecuteMetaCommand {
            meta_command,
            payload,
        } => format!(
            "execute-meta-command {} bytes {} refs {}",
            meta_command.raw(),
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
        } => format!("copy-tiles-async {} -> {}", resource.raw(), buffer.raw()),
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
            source.raw(),
            source_subresource,
            destination.raw(),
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
            heap.raw(),
            destination.raw(),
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
            fence.raw()
        ),
        md::Command::LinearAlgebraMatrixConversion { conversions } => format!(
            "convert-linalg count {} first {} -> {}",
            conversions.len(),
            conversions.first().map_or_else(
                || "none".to_owned(),
                |item| format!("{}@{}", item.source.resource.raw(), item.source.offset)
            ),
            conversions.first().map_or_else(
                || "none".to_owned(),
                |item| format!(
                    "{}@{}",
                    item.destination.resource.raw(),
                    item.destination.offset
                )
            )
        ),
        md::Command::DescriptorWrites { writes } => format!(
            "descriptor-writes count {} first {}:{}",
            writes.len(),
            writes.first().map_or(0, |write| write.reference.heap.raw()),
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
            decoder.raw(),
            output
                .texture
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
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
            processor.raw(),
            inputs.len(),
            output.streams[0]
                .texture
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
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
            estimator.raw(),
            input
                .input_texture
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            input.input_subresource,
            input
                .reference_texture
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            input.reference_subresource,
            output
                .motion_vector_heap
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::VideoResolveMotionVectorHeap { output, input } => format!(
            "video-resolve-motion heap {} {}x{} -> {}@{},{},{}#{}",
            input
                .motion_vector_heap
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            input.pixel_width,
            input.pixel_height,
            output
                .motion_vector_texture
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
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
            encoder.raw(),
            heap.raw(),
            md::encoder_codec_name(input.picture.data.codec()),
            input.sequence.resolution.width,
            input.sequence.resolution.height,
            input
                .input_frame
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            input.input_subresource,
            output
                .bitstream
                .buffer
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            output.bitstream.frame_start_offset,
            output
                .output_metadata
                .buffer
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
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
                    buffer.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
                ),
                md::VideoEncoderBitstreamOutput::Subregions {
                    buffer_mode,
                    subregions,
                } => format!("subregions mode {buffer_mode} count {}", subregions.len()),
            };
            format!(
                "video-encode1 encoder {} heap {} codec {} {}x{} input {}#{} optional {:#x} -> {bitstream} metadata {}@{}",
                encoder.raw(),
                heap.raw(),
                md::encoder_codec_name(input.picture.data.codec()),
                input.sequence.resolution.width,
                input.sequence.resolution.height,
                input
                    .input_frame
                    .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
                input.input_subresource,
                input.optional_metadata,
                output
                    .output_metadata
                    .buffer
                    .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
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
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            input.hw_metadata.offset,
            output
                .resolved_layout
                .buffer
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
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
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            input.hw_metadata.offset,
            output
                .resolved_layout
                .buffer
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            output.resolved_layout.offset,
            output
                .output_qp_map
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            output
                .output_satd_map
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            output
                .output_bit_allocation_map
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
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
                .map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::VideoInitializeExtensionCommand {
            extension_command,
            parameters,
        } => format!(
            "video-initialize-extension command {} bytes {} refs {}",
            extension_command.raw(),
            parameters.data.len(),
            parameters.references.len()
        ),
        md::Command::VideoExecuteExtensionCommand {
            extension_command,
            parameters,
        } => format!(
            "video-execute-extension command {} bytes {} refs {}",
            extension_command.raw(),
            parameters.data.len(),
            parameters.references.len()
        ),
        md::Command::VideoSetProtectedSession { session } => format!(
            "video-set-protected-session {}",
            session.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
    }
}
