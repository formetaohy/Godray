use std::borrow::Borrow;

use lampas_core::ObjectId;

use super as md;
use super::DescriptorRef;
use crate::ResourceAccess;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandReference {
    Resource(ObjectId),
    Descriptor(DescriptorRef),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandReferences {
    references: Vec<(CommandReference, ResourceAccess)>,
}

impl CommandReferences {
    pub fn push(&mut self, resource: ObjectId) {
        self.push_access(resource, ResourceAccess::ReadWrite);
    }

    pub fn read(&mut self, resource: ObjectId) {
        self.push_access(resource, ResourceAccess::Read);
    }

    pub fn write(&mut self, resource: ObjectId) {
        self.push_access(resource, ResourceAccess::Write);
    }

    fn push_access(&mut self, resource: ObjectId, access: ResourceAccess) {
        if !resource.is_none() {
            self.references
                .push((CommandReference::Resource(resource), access));
        }
    }

    pub fn extend(&mut self, resources: impl IntoIterator<Item = impl Borrow<ObjectId>>) {
        for resource in resources {
            self.push(*resource.borrow());
        }
    }

    pub fn read_extend(&mut self, resources: impl IntoIterator<Item = impl Borrow<ObjectId>>) {
        for resource in resources {
            self.read(*resource.borrow());
        }
    }

    pub fn write_extend(&mut self, resources: impl IntoIterator<Item = impl Borrow<ObjectId>>) {
        for resource in resources {
            self.write(*resource.borrow());
        }
    }

    pub fn descriptor(&mut self, reference: DescriptorRef) {
        self.descriptor_access(reference, ResourceAccess::ReadWrite);
    }

    pub fn read_descriptor(&mut self, reference: DescriptorRef) {
        self.descriptor_access(reference, ResourceAccess::Read);
    }

    pub fn write_descriptor(&mut self, reference: DescriptorRef) {
        self.descriptor_access(reference, ResourceAccess::Write);
    }

    fn descriptor_access(&mut self, reference: DescriptorRef, access: ResourceAccess) {
        self.references
            .push((CommandReference::Descriptor(reference), access));
    }

    pub fn into_references(self) -> Vec<CommandReference> {
        self.references
            .into_iter()
            .map(|(reference, _)| reference)
            .collect()
    }

    pub fn into_accesses(self) -> Vec<(CommandReference, ResourceAccess)> {
        self.references
    }
}

pub fn copy_location_resource(location: &md::TextureCopyLocation) -> ObjectId {
    match location {
        md::TextureCopyLocation::Resource { resource, .. }
        | md::TextureCopyLocation::PlacedFootprint { resource, .. } => *resource,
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
            out.write(*destination);
            out.read(*source);
        }
        md::Command::CopyTextureRegion {
            destination,
            source,
            ..
        } => {
            out.write(copy_location_resource(destination));
            out.read(copy_location_resource(source));
        }
        md::Command::Barrier(barrier) => match barrier {
            md::ResourceBarrier::Transition { resource, .. } => out.read(*resource),
            md::ResourceBarrier::Uav { resource } => {
                if let Some(resource) = resource {
                    out.read(*resource);
                }
            }
            md::ResourceBarrier::Aliasing { before, after } => {
                out.read_extend(before);
                out.read_extend(after);
            }
        },
        md::Command::SetGraphicsRootBufferView { kind, resource, .. }
        | md::Command::SetComputeRootBufferView { kind, resource, .. } => {
            if !resource.is_none() {
                match kind {
                    md::RootBufferViewKind::UnorderedAccess => out.write(*resource),
                    md::RootBufferViewKind::ConstantBuffer
                    | md::RootBufferViewKind::ShaderResource => out.read(*resource),
                }
            }
        }
        md::Command::IASetVertexBuffers { views, .. } => {
            out.read_extend(views.iter().map(|view| view.resource));
        }
        md::Command::IASetIndexBuffer { view } => {
            if let Some(view) = view.as_ref() {
                out.read(view.resource);
            }
        }
        md::Command::SetGraphicsRootDescriptorTable { base, .. }
        | md::Command::SetComputeRootDescriptorTable { base, .. } => {
            out.read_descriptor(*base);
        }
        md::Command::OMSetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            for target in render_targets {
                out.write_descriptor(*target);
            }
            if let Some(target) = depth_stencil {
                out.write_descriptor(*target);
            }
        }
        md::Command::ClearDepthStencilView { view, .. }
        | md::Command::ClearRenderTargetView { view, .. } => {
            out.write_descriptor(*view);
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
            out.write_descriptor(*gpu_view);
            out.read_descriptor(*cpu_view);
            out.write(*resource);
        }
        md::Command::ResolveSubresource {
            destination,
            source,
            ..
        } => {
            out.write(*destination);
            out.read(*source);
        }
        md::Command::ExecuteIndirect {
            argument_buffer,
            count_buffer,
            ..
        } => {
            out.read(*argument_buffer);
            if let Some(buffer) = count_buffer {
                out.read(*buffer);
            }
        }
        md::Command::SOSetTargets { targets, .. } => {
            for target in targets {
                out.write(target.buffer);
                out.write(target.filled_size_buffer);
            }
        }
        md::Command::ResolveQueryData { destination, .. } => out.write(*destination),
        md::Command::SetPredication {
            buffer: Some(buffer),
            ..
        } => out.read(*buffer),
        md::Command::CopyTiles {
            resource,
            buffer,
            flags,
            ..
        } => push_tile_copy_access(*resource, *buffer, *flags, out),
        md::Command::EnhancedBarriers { barriers } => {
            for barrier in barriers {
                match barrier {
                    md::EnhancedBarrier::Texture { resource, .. }
                    | md::EnhancedBarrier::Buffer { resource, .. } => out.read(*resource),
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
            out.write(*destination);
            out.read(*source);
        }
        md::Command::RSSetShadingRateImage {
            resource: Some(resource),
        } => {
            out.read(*resource);
        }
        md::Command::WriteBufferImmediate { values, .. } => {
            out.write_extend(values.iter().map(|value| value.resource));
        }
        md::Command::BuildRaytracingAccelerationStructure { build } => {
            out.write(build.destination.resource);
            if let Some(source) = build.source {
                out.read(source.resource);
            }
            if let Some(scratch) = build.scratch {
                out.push(scratch.resource);
            }
            for info in &build.postbuild {
                out.write(info.destination.resource);
            }
            match &build.inputs {
                md::AccelerationStructureInputs::TopLevel { instance_descs, .. } => {
                    if let Some(address) = instance_descs {
                        out.read(address.resource);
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
                                    out.read(address.resource);
                                }
                                if let Some(buffer) = triangles.vertex_buffer {
                                    out.read(buffer.address.resource);
                                }
                            }
                            md::AccelerationStructureGeometry::Aabbs { aabbs, .. } => {
                                if let Some(buffer) = aabbs.aabbs {
                                    out.read(buffer.address.resource);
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
                                    out.read(address.resource);
                                }
                                if let Some(buffer) = triangles.vertex_buffer {
                                    out.read(buffer.address.resource);
                                }
                                if let Some(buffer) = linkage.index_buffer {
                                    out.read(buffer.address.resource);
                                }
                                if let Some(address) = linkage.array {
                                    out.read(address.resource);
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
                        out.read(address.resource);
                    }
                    if let Some(buffer) = per_omm_descs {
                        out.read(buffer.address.resource);
                    }
                }
            }
        }
        md::Command::EmitRaytracingPostbuildInfo { emit } => {
            out.write(emit.destination.resource);
            out.read_extend(emit.sources.iter().map(|source| source.resource));
        }
        md::Command::CopyRaytracingAccelerationStructure { copy } => {
            out.write(copy.destination.resource);
            out.read(copy.source.resource);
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
                out.read(address.resource);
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
                out.read(range.address.resource);
            }
        }
        md::Command::DispatchGraph { input } => match input {
            md::DispatchGraphInput::NodeGpu(address)
            | md::DispatchGraphInput::MultiNodeGpu(address) => {
                out.read(address.resource);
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
                for (address, access) in operation.addresses() {
                    match access {
                        md::RtAsAccess::Read => out.read(address.resource),
                        md::RtAsAccess::Write => out.write(address.resource),
                        md::RtAsAccess::ReadWrite => out.push(address.resource),
                    }
                }
            }
        }
        md::Command::BeginRenderPass {
            render_targets,
            depth_stencil,
            ..
        } => {
            for target in render_targets {
                out.write_descriptor(target.view);
                if let md::RenderPassEndingAccess::Resolve(resolve) = &target.ending {
                    out.read(resolve.source);
                    out.write(resolve.destination);
                }
            }
            if let Some(depth) = depth_stencil {
                out.write_descriptor(depth.view);
                for ending in [&depth.depth_ending, &depth.stencil_ending] {
                    if let md::RenderPassEndingAccess::Resolve(resolve) = ending {
                        out.read(resolve.source);
                        out.write(resolve.destination);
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
            out.write(*destination);
            out.read(*source);
            out.read_extend(dependencies.iter().map(|dependency| dependency.resource));
        }
        md::Command::DiscardResource { resource, .. } => out.write(*resource),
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
                out.write(region.destination);
                out.read(region.source);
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
                        out.write(*destination);
                        out.read(*source);
                    }
                    md::TextureCopyDesc::BufferToTexture {
                        buffer, texture, ..
                    } => {
                        out.read(*buffer);
                        out.write(*texture);
                    }
                    md::TextureCopyDesc::TextureToBuffer {
                        buffer, texture, ..
                    } => {
                        out.read(*texture);
                        out.write(*buffer);
                    }
                }
            }
        }
        md::Command::CopyResources { pairs } => {
            for pair in pairs {
                out.write(pair.destination);
                out.read(pair.source);
            }
        }
        md::Command::CopyTilesAsync {
            resource,
            buffer,
            flags,
            ..
        } => push_tile_copy_access(*resource, *buffer, *flags, out),
        md::Command::ResolveSubresourceRegionAsync {
            destination,
            source,
            ..
        } => {
            out.write(*destination);
            out.read(*source);
        }
        md::Command::ResolveQueryDataAsync { destination, .. } => out.write(*destination),
        md::Command::ClearTextureSubresources { clears } => {
            out.write_extend(clears.iter().map(|clear| clear.texture));
        }
        md::Command::FillBuffers { fills } => {
            out.write_extend(fills.iter().map(|fill| fill.buffer));
        }
        md::Command::FenceWaitBarrier { barriers, .. }
        | md::Command::FenceSignalBarrier { barriers, .. } => {
            for barrier in barriers {
                match barrier {
                    md::EnhancedBarrier::Texture { resource, .. }
                    | md::EnhancedBarrier::Buffer { resource, .. } => out.read(*resource),
                    md::EnhancedBarrier::Global { .. }
                    | md::EnhancedBarrier::DescriptorHeap { .. } => {}
                }
            }
        }
        md::Command::LinearAlgebraMatrixConversion { conversions } => {
            for conversion in conversions {
                out.read(conversion.source.resource);
                out.write(conversion.destination.resource);
            }
        }
        md::Command::VideoDecodeFrame { output, input, .. } => {
            for frame in &input.reference_frames {
                if let Some(texture) = frame.texture {
                    out.read(texture);
                }
            }
            if let Some(buffer) = input.compressed_bitstream.buffer {
                out.read(buffer);
            }
            if let Some(texture) = output.conversion.reference_texture {
                out.read(texture);
            }
            if let Some(texture) = output.texture {
                out.write(texture);
            }
            if let Some(histograms) = &output.histograms {
                for histogram in histograms {
                    if let Some(buffer) = histogram.buffer {
                        out.write(buffer);
                    }
                }
            }
        }
        md::Command::VideoProcessFrames { output, inputs, .. } => {
            for input in inputs {
                for stream in &input.streams {
                    if let Some(texture) = stream.texture {
                        out.read(texture);
                    }
                    for frame in stream.past_frames.iter().chain(stream.future_frames.iter()) {
                        if let Some(texture) = frame.texture {
                            out.read(texture);
                        }
                    }
                }
                if let Some(lut) = &input.lut {
                    out.read_extend(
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
                    out.write(texture);
                }
            }
        }
        md::Command::VideoEstimateMotion { input, .. } => {
            if let Some(texture) = input.input_texture {
                out.read(texture);
            }
            if let Some(texture) = input.reference_texture {
                out.read(texture);
            }
        }
        md::Command::VideoResolveMotionVectorHeap { output, .. } => {
            if let Some(texture) = output.motion_vector_texture {
                out.write(texture);
            }
        }
        md::Command::VideoEncodeFrame { input, output, .. } => {
            out.read_extend(
                input
                    .picture
                    .reference_frames
                    .iter()
                    .filter_map(|frame| frame.texture),
            );
            if let Some(frame) = input.input_frame {
                out.read(frame);
            }
            if let Some(buffer) = output.bitstream.buffer {
                out.write(buffer);
            }
            if let Some(texture) = output.reconstructed_picture.texture {
                out.write(texture);
            }
            if let Some(buffer) = output.output_metadata.buffer {
                out.write(buffer);
            }
        }
        md::Command::VideoEncodeFrame1 { input, output, .. } => {
            push_picture_control1_resources(&input.picture, out);
            if let Some(frame) = input.input_frame {
                out.read(frame);
            }
            match &output.bitstream {
                md::VideoEncoderBitstreamOutput::FullFrame { buffer, .. } => {
                    out.write_extend(buffer);
                }
                md::VideoEncoderBitstreamOutput::Subregions { subregions, .. } => {
                    for subregion in subregions {
                        out.write_extend(
                            [subregion.bitstream, subregion.size, subregion.offset_buffer]
                                .into_iter()
                                .flatten(),
                        );
                    }
                }
            }
            if let Some(texture) = output.reconstructed_picture.texture {
                out.write(texture);
            }
            if let Some(picture) = output.frame_analysis_reconstructed_picture
                && let Some(texture) = picture.texture
            {
                out.write(texture);
            }
            if let Some(buffer) = output.output_metadata.buffer {
                out.write(buffer);
            }
        }
        md::Command::VideoResolveEncoderOutputMetadata { input, output } => {
            out.write_extend(
                [input.hw_metadata.buffer, output.resolved_layout.buffer]
                    .into_iter()
                    .flatten(),
            );
        }
        md::Command::VideoResolveEncoderOutputMetadata1 { input, output } => {
            out.write_extend(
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
                    out.read_extend(quantization_map);
                }
                md::VideoEncoderInputMapData::DirtyRegions {
                    dirty_regions_map, ..
                } => {
                    out.read_extend(dirty_regions_map);
                }
                md::VideoEncoderInputMapData::MotionVectors(map) => {
                    out.read_extend(map.motion_vector_maps.iter().flatten());
                    out.read_extend(map.motion_vector_maps_metadata.iter().flatten());
                }
            }
            out.write_extend(output.layout_buffer);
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

fn push_tile_copy_access(
    resource: ObjectId,
    buffer: ObjectId,
    flags: u32,
    out: &mut CommandReferences,
) {
    const LINEAR_BUFFER_TO_TILED: u32 = 2;
    const TILED_TO_LINEAR_BUFFER: u32 = 4;
    match (
        flags & LINEAR_BUFFER_TO_TILED != 0,
        flags & TILED_TO_LINEAR_BUFFER != 0,
    ) {
        (true, false) => {
            out.read(buffer);
            out.write(resource);
        }
        (false, true) => {
            out.read(resource);
            out.write(buffer);
        }
        _ => {
            out.push(resource);
            out.push(buffer);
        }
    }
}

fn push_picture_control1_resources(
    picture: &md::VideoEncoderPictureControl1,
    out: &mut CommandReferences,
) {
    out.read_extend(
        picture
            .reference_frames
            .iter()
            .filter_map(|frame| frame.texture),
    );
    if let Some(md::VideoEncoderFrameMotionVectors::Gpu(resource)) = &picture.motion_vectors {
        out.read(*resource);
    }
    if let Some(md::VideoEncoderDirtyRegions::Gpu(resource)) = &picture.dirty_regions {
        out.read(*resource);
    }
    out.read_extend(picture.quantization_texture_map);
    if let Some(analysis) = &picture.frame_analysis {
        out.read_extend(analysis.downscaled_frame);
        out.read_extend(
            analysis
                .downscaled_references
                .iter()
                .filter_map(|frame| frame.texture),
        );
    }
}
