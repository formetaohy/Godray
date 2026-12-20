use lampas_core::ObjectId;

use lampas_model::metal as md;

fn reference(id: impl std::borrow::Borrow<ObjectId>) -> String {
    crate::adapter::format::reference(*id.borrow())
}

fn option_id(value: Option<ObjectId>) -> String {
    value.map_or_else(|| "none".to_owned(), reference)
}

pub fn command_description(command: &md::Command) -> String {
    match command {
        md::Command::BeginRenderPass(desc) => {
            let colors = desc.color_attachments.len();
            let depth = option_id(desc.depth_attachment.as_ref().map(|a| a.texture));
            let stencil = option_id(desc.stencil_attachment.as_ref().map(|a| a.texture));
            let options = if desc.encoder_options == 0 {
                String::new()
            } else {
                format!(" options 0x{:x}", desc.encoder_options)
            };
            format!("begin-render-pass colors {colors} depth {depth} stencil {stencil}{options}")
        }
        md::Command::BeginCompute => "begin-compute".to_owned(),
        md::Command::BeginBlit => "begin-blit".to_owned(),
        md::Command::EndEncoding => "end-encoding".to_owned(),
        md::Command::SetRenderPipelineState(pipeline) => {
            format!("render-pipeline {}", option_id(*pipeline))
        }
        md::Command::SetComputePipelineState(pipeline) => {
            format!("compute-pipeline {}", option_id(*pipeline))
        }
        md::Command::SetVertexBuffer {
            index,
            resource,
            offset,
        } => format!("vertex-buffer {index} {}@{offset}", option_id(*resource)),
        md::Command::SetFragmentBuffer {
            index,
            resource,
            offset,
        } => format!("fragment-buffer {index} {}@{offset}", option_id(*resource)),
        md::Command::SetVertexBytes { index, data } => {
            format!("vertex-bytes {index} bytes {}", data.len())
        }
        md::Command::SetFragmentBytes { index, data } => {
            format!("fragment-bytes {index} bytes {}", data.len())
        }
        md::Command::SetVertexTexture { index, texture } => {
            format!("vertex-texture {index} {}", option_id(*texture))
        }
        md::Command::SetFragmentTexture { index, texture } => {
            format!("fragment-texture {index} {}", option_id(*texture))
        }
        md::Command::SetVertexSampler { index, sampler } => {
            format!("vertex-sampler {index} {}", option_id(*sampler))
        }
        md::Command::SetFragmentSampler { index, sampler } => {
            format!("fragment-sampler {index} {}", option_id(*sampler))
        }
        md::Command::SetComputeBuffer {
            index,
            resource,
            offset,
        } => format!("compute-buffer {index} {}@{offset}", option_id(*resource)),
        md::Command::SetComputeBytes { index, data } => {
            format!("compute-bytes {index} bytes {}", data.len())
        }
        md::Command::SetComputeTexture { index, texture } => {
            format!("compute-texture {index} {}", option_id(*texture))
        }
        md::Command::SetComputeSampler { index, sampler } => {
            format!("compute-sampler {index} {}", option_id(*sampler))
        }
        md::Command::SetViewport(viewport) => format!(
            "viewport {}x{}+{}+{}",
            crate::adapter::format::short(viewport.width),
            crate::adapter::format::short(viewport.height),
            crate::adapter::format::short(viewport.origin_x),
            crate::adapter::format::short(viewport.origin_y)
        ),
        md::Command::SetScissorRect(rect) => {
            format!(
                "scissor-rect {}x{}+{}+{}",
                rect.width, rect.height, rect.x, rect.y
            )
        }
        md::Command::SetDepthStencilState(state) => {
            format!("depth-stencil-state {}", option_id(*state))
        }
        md::Command::SetBlendColor(color) => format!(
            "blend-color {} {} {} {}",
            crate::adapter::format::short(f64::from(color[0])),
            crate::adapter::format::short(f64::from(color[1])),
            crate::adapter::format::short(f64::from(color[2])),
            crate::adapter::format::short(f64::from(color[3]))
        ),
        md::Command::SetCullMode(mode) => format!("cull-mode {mode}"),
        md::Command::SetFrontFacingWinding(winding) => format!("front-facing-winding {winding}"),
        md::Command::SetTriangleFillMode(mode) => format!("triangle-fill-mode {mode}"),
        md::Command::DrawPrimitives(draw) => format!(
            "draw primitives {} vertex {}..{} instances {} base {}",
            draw.primitive_type,
            draw.vertex_start,
            draw.vertex_start.saturating_add(draw.vertex_count),
            draw.instance_count,
            draw.base_instance
        ),
        md::Command::DrawIndexedPrimitives(draw) => format!(
            "draw-indexed primitives {} count {} type {} buffer {}@{offset} instances {} baseVertex {} base {}",
            draw.primitive_type,
            draw.index_count,
            draw.index_type,
            option_id(draw.index_buffer),
            draw.instance_count,
            draw.base_vertex,
            draw.base_instance,
            offset = draw.index_buffer_offset
        ),
        md::Command::DrawPatches(draw) => format!(
            "draw-patches control {} patches {}..{} patch-buffer {}@{offset} instances {} base {} factor {}@{factor_offset} stride {factor_stride}",
            draw.control_points,
            draw.patch_start,
            draw.patch_start.saturating_add(draw.patch_count),
            option_id(draw.patch_index_buffer),
            draw.instance_count,
            draw.base_instance,
            reference(draw.tessellation_factor_buffer),
            offset = draw.patch_index_buffer_offset,
            factor_offset = draw.tessellation_factor_buffer_offset,
            factor_stride = draw.tessellation_factor_buffer_instance_stride
        ),
        md::Command::DrawIndexedPatches(draw) => format!(
            "draw-indexed-patches control {} patches {}..{} patch-buffer {}@{offset} control-points {}@{control_offset} instances {} base {} factor {}@{factor_offset} stride {factor_stride}",
            draw.control_points,
            draw.patch_start,
            draw.patch_start.saturating_add(draw.patch_count),
            option_id(draw.patch_index_buffer),
            reference(draw.control_point_index_buffer),
            draw.instance_count,
            draw.base_instance,
            reference(draw.tessellation_factor_buffer),
            offset = draw.patch_index_buffer_offset,
            control_offset = draw.control_point_index_buffer_offset,
            factor_offset = draw.tessellation_factor_buffer_offset,
            factor_stride = draw.tessellation_factor_buffer_instance_stride
        ),
        md::Command::SetTessellationFactorScale(scale) => {
            format!("set-tessellation-factor-scale scale {scale}")
        }
        md::Command::DispatchThreadgroups {
            groups,
            threads_per_threadgroup,
        } => format!(
            "dispatch-threadgroups {}x{}x{} threadgroup {}x{}x{}",
            groups[0],
            groups[1],
            groups[2],
            threads_per_threadgroup[0],
            threads_per_threadgroup[1],
            threads_per_threadgroup[2]
        ),
        md::Command::DispatchThreads {
            threads,
            threads_per_threadgroup,
        } => format!(
            "dispatch-threads {}x{}x{} threadgroup {}x{}x{}",
            threads[0],
            threads[1],
            threads[2],
            threads_per_threadgroup[0],
            threads_per_threadgroup[1],
            threads_per_threadgroup[2]
        ),
        md::Command::CopyBufferToBuffer {
            source,
            source_offset,
            destination,
            destination_offset,
            size,
        } => format!(
            "copy-buffer {}@{source_offset} -> {}@{destination_offset} size {size}",
            reference(source),
            reference(destination)
        ),
        md::Command::FillBuffer {
            buffer,
            location,
            length,
            value,
        } => format!(
            "fill-buffer {}@{location} size {length} value {value}",
            reference(buffer)
        ),
        md::Command::DrawPrimitivesIndirect {
            primitive_type,
            indirect_buffer,
            indirect_buffer_offset,
        } => format!(
            "draw primitives-indirect {primitive_type} indirect {}@{indirect_buffer_offset}",
            reference(indirect_buffer)
        ),
        md::Command::DrawIndexedPrimitivesIndirect {
            primitive_type,
            index_type,
            index_buffer,
            index_buffer_offset,
            indirect_buffer,
            indirect_buffer_offset,
        } => format!(
            "draw-indexed primitives-indirect {primitive_type} type {index_type} buffer {}@{index_buffer_offset} indirect {}@{indirect_buffer_offset}",
            option_id(*index_buffer),
            reference(indirect_buffer)
        ),
        md::Command::DispatchThreadgroupsIndirect {
            indirect_buffer,
            indirect_buffer_offset,
            threads_per_threadgroup,
        } => format!(
            "dispatch-threadgroups-indirect {}@{indirect_buffer_offset} threadgroup {}x{}x{}",
            reference(indirect_buffer),
            threads_per_threadgroup[0],
            threads_per_threadgroup[1],
            threads_per_threadgroup[2]
        ),
        md::Command::ExecuteIndirect { buffer, range } => match range {
            md::IndirectRange::Range { location, length } => format!(
                "execute-indirect {} commands {location}..{}",
                reference(buffer),
                location.saturating_add(*length)
            ),
            md::IndirectRange::Buffer {
                buffer: range_buffer,
                offset,
            } => format!(
                "execute-indirect {} range-buffer {}@{offset}",
                reference(buffer),
                reference(range_buffer)
            ),
        },
        md::Command::SetRenderArgumentTable { stages, table } => {
            format!(
                "render-argument-table {} stages 0x{stages:x}",
                reference(table)
            )
        }
        md::Command::SetComputeArgumentTable(table) => {
            format!("compute-argument-table {}", option_id(*table))
        }
        md::Command::SetArgumentTableState { table, state } => format!(
            "argument-table-state {} buffers {} textures {} samplers {}",
            reference(table),
            state.buffers.len(),
            state.textures.len(),
            state.samplers.len()
        ),
        md::Command::SetDepthBias {
            depth_bias,
            slope_scale,
            clamp,
        } => format!("depth-bias {depth_bias} {slope_scale} {clamp}"),
        md::Command::SetDepthClipMode(mode) => format!("depth-clip-mode {mode}"),
        md::Command::SetStencilReferenceValue(value) => format!("stencil-reference {value}"),
        md::Command::SetStencilFrontBackReferenceValue { front, back } => {
            format!("stencil-reference front {front} back {back}")
        }
        md::Command::SetVisibilityResultMode { mode, offset } => {
            format!("visibility-result mode {mode} offset {offset}")
        }
        md::Command::DrawMeshThreadgroups {
            threadgroups,
            threads_per_object,
            threads_per_mesh,
        } => format!(
            "draw-mesh-threadgroups {}x{}x{} object {}x{}x{} mesh {}x{}x{}",
            threadgroups[0],
            threadgroups[1],
            threadgroups[2],
            threads_per_object[0],
            threads_per_object[1],
            threads_per_object[2],
            threads_per_mesh[0],
            threads_per_mesh[1],
            threads_per_mesh[2]
        ),
        md::Command::DrawMeshThreads {
            threads,
            threads_per_object,
            threads_per_mesh,
        } => format!(
            "draw-mesh-threads {}x{}x{} object {}x{}x{} mesh {}x{}x{}",
            threads[0],
            threads[1],
            threads[2],
            threads_per_object[0],
            threads_per_object[1],
            threads_per_object[2],
            threads_per_mesh[0],
            threads_per_mesh[1],
            threads_per_mesh[2]
        ),
        md::Command::DrawMeshThreadgroupsIndirect {
            indirect_buffer,
            indirect_buffer_offset,
            threads_per_object,
            threads_per_mesh,
        } => format!(
            "draw-mesh-threadgroups-indirect {}@{indirect_buffer_offset} object {}x{}x{} mesh {}x{}x{}",
            reference(indirect_buffer),
            threads_per_object[0],
            threads_per_object[1],
            threads_per_object[2],
            threads_per_mesh[0],
            threads_per_mesh[1],
            threads_per_mesh[2]
        ),
        md::Command::DispatchThreadsPerTile { threads_per_tile } => format!(
            "dispatch-threads-per-tile {}x{}x{}",
            threads_per_tile[0], threads_per_tile[1], threads_per_tile[2]
        ),
        md::Command::DispatchThreadsIndirect {
            indirect_buffer,
            indirect_buffer_offset,
        } => format!(
            "dispatch-threads-indirect {}@{indirect_buffer_offset}",
            reference(indirect_buffer)
        ),
        md::Command::SetThreadgroupMemoryLength { length, index } => {
            format!("threadgroup-memory {index} length {length}")
        }
        md::Command::BeginAccelerationStructure => "begin-acceleration-structure".to_owned(),
        md::Command::BuildAccelerationStructure {
            destination,
            scratch_buffer,
            scratch_offset,
            ..
        } => format!(
            "build-acceleration-structure {} scratch {}@{scratch_offset}",
            reference(destination),
            reference(scratch_buffer)
        ),
        md::Command::RefitAccelerationStructure {
            source,
            destination,
            scratch_buffer,
            scratch_offset,
            options,
            ..
        } => format!(
            "refit-acceleration-structure {} destination {} scratch {}@{scratch_offset} options {}",
            reference(source),
            option_id(*destination),
            option_id(*scratch_buffer),
            options.map_or_else(|| "-".to_owned(), |value| value.to_string())
        ),
        md::Command::CopyAccelerationStructure {
            source,
            destination,
        } => format!(
            "copy-acceleration-structure {} -> {}",
            reference(source),
            reference(destination)
        ),
        md::Command::CopyAndCompactAccelerationStructure {
            source,
            destination,
        } => format!(
            "copy-and-compact-acceleration-structure {} -> {}",
            reference(source),
            reference(destination)
        ),
        md::Command::WriteCompactedAccelerationStructureSize {
            acceleration_structure,
            buffer,
            offset,
            ..
        } => format!(
            "write-compacted-acceleration-structure-size {} -> {}@{offset}",
            reference(acceleration_structure),
            reference(buffer)
        ),
        md::Command::SetObjectBuffer {
            index,
            resource,
            offset,
        } => format!("object-buffer {index} {}@{offset}", option_id(*resource)),
        md::Command::SetMeshBuffer {
            index,
            resource,
            offset,
        } => format!("mesh-buffer {index} {}@{offset}", option_id(*resource)),
        md::Command::SetTileBuffer {
            index,
            resource,
            offset,
        } => format!("tile-buffer {index} {}@{offset}", option_id(*resource)),
        md::Command::SetObjectBytes { index, data } => {
            format!("object-bytes {index} bytes {}", data.len())
        }
        md::Command::SetMeshBytes { index, data } => {
            format!("mesh-bytes {index} bytes {}", data.len())
        }
        md::Command::SetTileBytes { index, data } => {
            format!("tile-bytes {index} bytes {}", data.len())
        }
        md::Command::SetObjectTexture { index, texture } => {
            format!("object-texture {index} {}", option_id(*texture))
        }
        md::Command::SetMeshTexture { index, texture } => {
            format!("mesh-texture {index} {}", option_id(*texture))
        }
        md::Command::SetTileTexture { index, texture } => {
            format!("tile-texture {index} {}", option_id(*texture))
        }
        md::Command::SetObjectSampler { index, sampler } => {
            format!("object-sampler {index} {}", option_id(*sampler))
        }
        md::Command::SetMeshSampler { index, sampler } => {
            format!("mesh-sampler {index} {}", option_id(*sampler))
        }
        md::Command::SetTileSampler { index, sampler } => {
            format!("tile-sampler {index} {}", option_id(*sampler))
        }
        md::Command::SetObjectThreadgroupMemoryLength { length, index } => {
            format!("object-threadgroup-memory {index} length {length}")
        }
        md::Command::SetRenderThreadgroupMemoryLength {
            length,
            offset,
            index,
        } => format!("threadgroup-memory {index} offset {offset} length {length}"),
        md::Command::PushDebugGroup { label } => format!("push-debug-group \"{label}\""),
        md::Command::PopDebugGroup => "pop-debug-group".to_owned(),
        md::Command::SetRenderAccelerationStructure {
            stage,
            index,
            acceleration_structure,
        } => format!(
            "{}-acceleration-structure {index} {}",
            md::render_stage_name(*stage),
            option_id(*acceleration_structure)
        ),
        md::Command::SetRenderVisibleFunctionTable {
            stage,
            index,
            table,
        } => format!(
            "{}-visible-function-table {index} {}",
            md::render_stage_name(*stage),
            option_id(*table)
        ),
        md::Command::SetRenderIntersectionFunctionTable {
            stage,
            index,
            table,
        } => format!(
            "{}-intersection-function-table {index} {}",
            md::render_stage_name(*stage),
            option_id(*table)
        ),
        md::Command::SetComputeAccelerationStructure {
            index,
            acceleration_structure,
        } => format!(
            "compute-acceleration-structure {index} {}",
            option_id(*acceleration_structure)
        ),
        md::Command::SetComputeVisibleFunctionTable { index, table } => {
            format!(
                "compute-visible-function-table {index} {}",
                option_id(*table)
            )
        }
        md::Command::SetComputeIntersectionFunctionTable { index, table } => format!(
            "compute-intersection-function-table {index} {}",
            option_id(*table)
        ),
        md::Command::BeginMachineLearning => "begin-machine-learning".to_owned(),
        md::Command::SetMachineLearningPipelineState(pipeline) => {
            format!("machine-learning-pipeline {}", option_id(*pipeline))
        }
        md::Command::SetMachineLearningArgumentTable(table) => {
            format!("machine-learning-argument-table {}", option_id(*table))
        }
        md::Command::DispatchNetwork { intermediates_heap } => {
            format!("dispatch-network heap {}", reference(intermediates_heap))
        }
        md::Command::CopyTensor {
            source,
            source_origin,
            source_dimensions,
            destination,
            destination_origin,
            destination_dimensions,
        } => format!(
            "copy-tensor {} origin {} dims {} -> {} origin {} dims {}",
            reference(source),
            format_extents(source_origin),
            format_extents(source_dimensions),
            reference(destination),
            format_extents(destination_origin),
            format_extents(destination_dimensions)
        ),
        md::Command::SetColorAttachmentMap(mapping) => match mapping {
            Some(mapping) => format!(
                "color-attachment-map {}",
                mapping
                    .physical
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            None => "color-attachment-map none".to_owned(),
        },
        md::Command::SetColorStoreAction { action, index } => {
            format!("color-store-action {action} {index}")
        }
        md::Command::SetDepthStoreAction(action) => format!("depth-store-action {action}"),
        md::Command::SetStencilStoreAction(action) => format!("stencil-store-action {action}"),
        md::Command::Barrier(barrier) => format!(
            "barrier kind {} stages 0x{:x}->0x{:x} visibility 0x{:x}",
            barrier.kind, barrier.after_stages, barrier.before_stages, barrier.visibility
        ),
        md::Command::MemoryBarrier(barrier) => format!(
            "memory-barrier scope 0x{:x} stages 0x{:x}->0x{:x} resources {}",
            barrier.scope,
            barrier.after_stages,
            barrier.before_stages,
            barrier
                .resources
                .iter()
                .map(reference)
                .collect::<Vec<_>>()
                .join(",")
        ),
        md::Command::UpdateFence { fence, stages } => match stages {
            Some(stages) => format!("update-fence {} after 0x{:x}", reference(fence), stages),
            None => format!("update-fence {}", reference(fence)),
        },
        md::Command::WaitForFence { fence, stages } => match stages {
            Some(stages) => format!("wait-fence {} before 0x{:x}", reference(fence), stages),
            None => format!("wait-fence {}", reference(fence)),
        },
        md::Command::SignalEvent { event, value } => {
            format!("signal-event {} value {}", reference(event), value)
        }
        md::Command::WaitEvent { event, value } => {
            format!("wait-event {} value {}", reference(event), value)
        }
        md::Command::CopyTextureToTexture {
            source,
            source_slice,
            source_level,
            source_origin,
            source_size,
            destination,
            destination_slice,
            destination_level,
            destination_origin,
        } => format!(
            "copy-texture {}@{}:{} origin {} size {} -> {}@{}:{} origin {}",
            reference(source),
            source_slice,
            source_level,
            format_vec3(*source_origin),
            format_vec3(*source_size),
            reference(destination),
            destination_slice,
            destination_level,
            format_vec3(*destination_origin)
        ),
        md::Command::CopyTextureToBuffer {
            source,
            source_slice,
            source_level,
            source_origin,
            source_size,
            destination,
            destination_offset,
            destination_bytes_per_row,
            destination_bytes_per_image,
            options,
        } => format!(
            "copy-texture-to-buffer {}@{}:{} origin {} size {} -> {}@{} row {} image {} options {}",
            reference(source),
            source_slice,
            source_level,
            format_vec3(*source_origin),
            format_vec3(*source_size),
            reference(destination),
            destination_offset,
            destination_bytes_per_row,
            destination_bytes_per_image,
            options
        ),
        md::Command::CopyBufferToTexture {
            source,
            source_offset,
            source_bytes_per_row,
            source_bytes_per_image,
            source_size,
            destination,
            destination_slice,
            destination_level,
            destination_origin,
            options,
        } => format!(
            "copy-buffer-to-texture {}@{} row {} image {} size {} -> {}@{}:{} origin {} options {}",
            reference(source),
            source_offset,
            source_bytes_per_row,
            source_bytes_per_image,
            format_vec3(*source_size),
            reference(destination),
            destination_slice,
            destination_level,
            format_vec3(*destination_origin),
            options
        ),
        md::Command::CopyTextureWhole {
            source,
            destination,
        } => format!(
            "copy-texture {} -> {}",
            reference(source),
            reference(destination)
        ),
        md::Command::CopyTextureSlices {
            source,
            source_slice,
            source_level,
            destination,
            destination_slice,
            destination_level,
            slice_count,
            level_count,
        } => format!(
            "copy-texture-slices {}@{}:{} -> {}@{}:{} slices {} levels {}",
            reference(source),
            source_slice,
            source_level,
            reference(destination),
            destination_slice,
            destination_level,
            slice_count,
            level_count
        ),
        md::Command::GenerateMipmaps { texture } => {
            format!("generate-mipmaps {}", reference(texture))
        }
    }
}

fn format_vec3(values: [u32; 3]) -> String {
    format!("{},{},{}", values[0], values[1], values[2])
}

pub(super) fn format_extents(values: &[u64]) -> String {
    if values.is_empty() {
        "scalar".to_owned()
    } else {
        values
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("x")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_debug_group_commands() {
        assert_eq!(
            command_description(&md::Command::PushDebugGroup {
                label: "Shadow pass".to_owned(),
            }),
            "push-debug-group \"Shadow pass\""
        );
        assert_eq!(
            command_description(&md::Command::PopDebugGroup),
            "pop-debug-group"
        );
        assert_eq!(
            command_description(&md::Command::SetColorAttachmentMap(Some(
                md::ColorAttachmentMapping::IDENTITY
            ))),
            "color-attachment-map 0,1,2,3,4,5,6,7"
        );
        assert_eq!(
            command_description(&md::Command::SetDepthStoreAction(1)),
            "depth-store-action 1"
        );
        assert_eq!(
            command_description(&md::Command::Barrier(md::Barrier {
                kind: md::BARRIER_CONSUMER,
                after_stages: 1,
                before_stages: 1 << 27,
                visibility: 3,
            })),
            "barrier kind 0 stages 0x1->0x8000000 visibility 0x3"
        );
    }
}
