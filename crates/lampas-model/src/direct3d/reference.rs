use std::borrow::Borrow;

use lampas_core::ObjectId;

use super as md;
use super::DescriptorRef;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandReference {
    Resource(ObjectId),
    Descriptor(DescriptorRef),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandReferences {
    references: Vec<CommandReference>,
}

impl CommandReferences {
    pub fn push(&mut self, resource: ObjectId) {
        if !resource.is_none() {
            self.references.push(CommandReference::Resource(resource));
        }
    }

    pub fn extend(&mut self, resources: impl IntoIterator<Item = impl Borrow<ObjectId>>) {
        for resource in resources {
            self.push(*resource.borrow());
        }
    }

    pub fn descriptor(&mut self, reference: DescriptorRef) {
        self.references
            .push(CommandReference::Descriptor(reference));
    }

    pub fn into_references(self) -> Vec<CommandReference> {
        self.references
    }
}

pub fn collect_command_references(command: &md::Command, out: &mut CommandReferences) {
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
            out.descriptor(*base);
        }
        md::Command::OMSetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            for target in render_targets {
                out.descriptor(*target);
            }
            if let Some(target) = depth_stencil {
                out.descriptor(*target);
            }
        }
        md::Command::ClearDepthStencilView { view, .. }
        | md::Command::ClearRenderTargetView { view, .. } => {
            out.descriptor(*view);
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
            out.descriptor(*gpu_view);
            out.descriptor(*cpu_view);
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
                            out.descriptor(*reference);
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
                out.descriptor(target.view);
                if let md::RenderPassEndingAccess::Resolve(resolve) = &target.ending {
                    out.push(resolve.source);
                    out.push(resolve.destination);
                }
            }
            if let Some(depth) = depth_stencil {
                out.descriptor(depth.view);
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
            push_picture_control1_resources(&input.picture, out);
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
}

fn push_picture_control1_resources(
    picture: &md::VideoEncoderPictureControl1,
    out: &mut CommandReferences,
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
