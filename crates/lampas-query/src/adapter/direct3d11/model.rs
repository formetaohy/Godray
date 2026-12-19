use lampas_direct3d::d3d11::Capture;
use lampas_model::direct3d11 as md;

fn format_f32(value: f32) -> String {
    crate::adapter::format::short(f64::from(value))
}

fn describe_box(rect: &lampas_model::direct3d::Box3D) -> String {
    format!(
        "{}..{}x{}..{}x{}..{}",
        rect.left, rect.right, rect.top, rect.bottom, rect.front, rect.back
    )
}

pub fn visit_expanded<'a>(
    capture: &'a Capture,
    command: &'a md::Command,
    depth: u32,
    sink: &mut impl FnMut(u32, &'a md::Command),
) {
    sink(depth, command);
    if let md::Command::ExecuteCommandList { list, .. } = command
        && depth < 8
        && let Some(definition) = capture.command_lists.get(list)
    {
        for inner in &definition.commands {
            visit_expanded(capture, inner, depth + 1, sink);
        }
    }
}

pub fn is_draw_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::Draw { .. }
            | md::Command::DrawIndexed { .. }
            | md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DrawAuto
            | md::Command::DrawInstancedIndirect { .. }
            | md::Command::DrawIndexedInstancedIndirect { .. }
            | md::Command::Dispatch { .. }
            | md::Command::DispatchIndirect { .. }
    )
}

pub fn command_contains_draw(capture: &Capture, command: &md::Command) -> bool {
    let mut found = false;
    visit_expanded(capture, command, 0, &mut |_, current| {
        found |= is_draw_command(current);
    });
    found
}

pub fn command_description(command: &md::Command) -> String {
    match command {
        md::Command::SetInputLayout(layout) => format!(
            "input-layout {}",
            layout.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetVertexBuffers { start_slot, slots } => {
            format!("vertex-buffers slot {start_slot} count {}", slots.len())
        }
        md::Command::SetIndexBuffer {
            resource,
            format,
            offset,
        } => format!(
            "index-buffer {}@{offset} format 0x{format:x}",
            resource.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetPrimitiveTopology(topology) => format!("topology {topology}"),
        md::Command::SetShader {
            stage,
            shader,
            class_instances,
        } => format!(
            "{} {}{}",
            stage.name(),
            shader.map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            if class_instances.is_empty() {
                String::new()
            } else {
                format!(" classInstances {}", class_instances.len())
            }
        ),
        md::Command::SetConstantBuffers {
            stage,
            start_slot,
            buffers,
        } => format!(
            "{}-constant-buffers slot {start_slot} count {}",
            stage.name(),
            buffers.len()
        ),
        md::Command::SetShaderResources {
            stage,
            start_slot,
            views,
        } => format!(
            "{}-shader-resources slot {start_slot} count {}",
            stage.name(),
            views.len()
        ),
        md::Command::SetSamplers {
            stage,
            start_slot,
            samplers,
        } => format!(
            "{}-samplers slot {start_slot} count {}",
            stage.name(),
            samplers.len()
        ),
        md::Command::SetUnorderedAccessViews {
            start_slot, views, ..
        } => format!(
            "unordered-access-views slot {start_slot} count {}",
            views.len()
        ),
        md::Command::SetRenderTargets {
            render_targets,
            depth_stencil,
        } => format!(
            "render-targets {} depth {}",
            render_targets.len(),
            depth_stencil.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets,
            depth_stencil,
            uav_start_slot,
            uavs,
            ..
        } => format!(
            "render-targets-and-uavs {} depth {} uav-slot {uav_start_slot} uavs {}",
            render_targets.as_ref().map_or(0, Vec::len),
            depth_stencil.map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            uavs.as_ref().map_or(0, Vec::len)
        ),
        md::Command::SetBlendState {
            state,
            factor,
            sample_mask,
        } => format!(
            "blend-state {} factor {} {} {} {} mask {sample_mask:#x}",
            state.map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            format_f32(factor[0]),
            format_f32(factor[1]),
            format_f32(factor[2]),
            format_f32(factor[3])
        ),
        md::Command::SetDepthStencilState { state, stencil_ref } => format!(
            "depth-stencil-state {} stencil-ref {stencil_ref}",
            state.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetRasterizerState(state) => format!(
            "rasterizer-state {}",
            state.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetViewports(viewports) => format!("viewports {}", viewports.len()),
        md::Command::SetScissorRects(rects) => format!("scissor-rects {}", rects.len()),
        md::Command::ClearRenderTargetView { view, color } => format!(
            "clear-render-target {} color {} {} {} {}",
            view.raw(),
            format_f32(color[0]),
            format_f32(color[1]),
            format_f32(color[2]),
            format_f32(color[3])
        ),
        md::Command::ClearDepthStencilView {
            view,
            flags,
            depth,
            stencil,
        } => format!(
            "clear-depth-stencil {} flags {flags:#x} depth {} stencil {stencil}",
            view.raw(),
            format_f32(*depth)
        ),
        md::Command::ClearUnorderedAccessViewUint { view, values } => format!(
            "clear-uav-uint {} {} {} {} {}",
            view.raw(),
            values[0],
            values[1],
            values[2],
            values[3]
        ),
        md::Command::ClearUnorderedAccessViewFloat { view, values } => format!(
            "clear-uav-float {} {} {} {} {}",
            view.raw(),
            format_f32(values[0]),
            format_f32(values[1]),
            format_f32(values[2]),
            format_f32(values[3])
        ),
        md::Command::Draw {
            vertex_count,
            start_vertex,
        } => format!("draw vertices {vertex_count} first {start_vertex}"),
        md::Command::DrawIndexed {
            index_count,
            start_index,
            base_vertex,
        } => format!(
            "draw-indexed indices {index_count} first-index {start_index} base-vertex {base_vertex}"
        ),
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex,
            start_instance,
        } => format!(
            "draw-instanced vertices {vertex_count_per_instance} instances {instance_count} first {start_vertex} first-instance {start_instance}"
        ),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        } => format!(
            "draw-indexed-instanced indices {index_count_per_instance} instances {instance_count} first-index {start_index} base-vertex {base_vertex} first-instance {start_instance}"
        ),
        md::Command::Dispatch { x, y, z } => format!("dispatch {x} {y} {z}"),
        md::Command::CopyResource {
            destination,
            source,
        } => format!("copy-resource {} -> {}", source.raw(), destination.raw()),
        md::Command::CopySubresourceRegion {
            destination,
            destination_subresource,
            destination_x,
            destination_y,
            destination_z,
            source,
            source_subresource,
            source_box,
        } => format!(
            "copy-subresource {}#{}@{destination_x},{destination_y},{destination_z} -> {}#{} box {}",
            source.raw(),
            source_subresource,
            destination.raw(),
            destination_subresource,
            source_box
                .as_ref()
                .map_or_else(|| "full".to_owned(), describe_box)
        ),
        md::Command::UpdateSubresource {
            destination,
            destination_subresource,
            destination_box,
            data,
        } => format!(
            "update-subresource {}#{} bytes {} box {}",
            destination.raw(),
            destination_subresource,
            data.len(),
            destination_box
                .as_ref()
                .map_or_else(|| "full".to_owned(), describe_box)
        ),
        md::Command::MapWrite {
            resource,
            subresource,
            map_type,
            data,
        } => format!(
            "map-write {}#{} type {map_type} bytes {}",
            resource.raw(),
            subresource,
            data.len()
        ),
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
        md::Command::GenerateMips(view) => format!("generate-mips {}", view.raw()),
        md::Command::SetConstantBufferRanges {
            stage,
            start_slot,
            buffers,
            ..
        } => format!(
            "{}-constant-buffer-ranges slot {start_slot} count {}",
            stage.name(),
            buffers.len()
        ),
        md::Command::DrawAuto => "draw-auto".to_owned(),
        md::Command::DrawInstancedIndirect { buffer, offset } => {
            format!("draw-instanced-indirect {}@{offset}", buffer.raw())
        }
        md::Command::DrawIndexedInstancedIndirect { buffer, offset } => {
            format!("draw-indexed-instanced-indirect {}@{offset}", buffer.raw())
        }
        md::Command::DispatchIndirect { buffer, offset } => {
            format!("dispatch-indirect {}@{offset}", buffer.raw())
        }
        md::Command::SetStreamOutputTargets { targets } => format!(
            "stream-output-targets {} count {}",
            targets
                .iter()
                .filter_map(|target| target.map(|target| target.buffer.raw()))
                .map(|raw| raw.to_string())
                .collect::<Vec<_>>()
                .join(","),
            targets.len()
        ),
        md::Command::BeginQuery(query) => format!("begin-query {}", query.raw()),
        md::Command::EndQuery(query) => format!("end-query {}", query.raw()),
        md::Command::SetPredication { predicate, value } => format!(
            "predication {} value {value}",
            predicate.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::CopyStructureCount {
            destination,
            destination_offset,
            source,
        } => format!(
            "copy-structure-count {}@{destination_offset} <- {}",
            destination.raw(),
            source.raw()
        ),
        md::Command::CopySubresourceRegion1 {
            destination,
            destination_subresource,
            destination_x,
            destination_y,
            destination_z,
            source,
            source_subresource,
            source_box,
            copy_flags,
        } => format!(
            "copy-subresource1 {}#{}@{destination_x},{destination_y},{destination_z} -> {}#{} box {} flags {copy_flags:#x}",
            source.raw(),
            source_subresource,
            destination.raw(),
            destination_subresource,
            source_box
                .as_ref()
                .map_or_else(|| "full".to_owned(), describe_box)
        ),
        md::Command::UpdateSubresource1 {
            destination,
            destination_subresource,
            destination_box,
            data,
            copy_flags,
        } => format!(
            "update-subresource1 {}#{} bytes {} box {} flags {copy_flags:#x}",
            destination.raw(),
            destination_subresource,
            data.len(),
            destination_box
                .as_ref()
                .map_or_else(|| "full".to_owned(), describe_box)
        ),
        md::Command::ClearView { view, color, rects } => format!(
            "clear-view {} color {} {} {} {} rects {}",
            view.raw(),
            format_f32(color[0]),
            format_f32(color[1]),
            format_f32(color[2]),
            format_f32(color[3]),
            rects.len()
        ),
        md::Command::DiscardResource(resource) => format!("discard-resource {}", resource.raw()),
        md::Command::DiscardView { view, rects } => {
            format!("discard-view {} rects {}", view.raw(), rects.len())
        }
        md::Command::SetResourceMinLOD { resource, min_lod } => format!(
            "resource-min-lod {} {}",
            resource.raw(),
            format_f32(*min_lod)
        ),
        md::Command::ExecuteCommandList {
            list,
            restore_state,
        } => format!(
            "execute-command-list {} restore {restore_state}",
            list.raw()
        ),
        md::Command::ClearState => "clear-state".to_owned(),
        md::Command::Flush => "flush".to_owned(),
        md::Command::SwapDeviceContextState { state, .. } => {
            format!("swap-context-state {}", state.raw())
        }
        md::Command::SignalFence { fence, value } => {
            format!("signal-fence {} {value}", fence.raw())
        }
        md::Command::WaitFence { fence, value } => format!("wait-fence {} {value}", fence.raw()),
        md::Command::Flush1 { context_type } => format!("flush1 {context_type}"),
        md::Command::SetHardwareProtectionState { enabled } => {
            format!("hardware-protection {enabled}")
        }
        md::Command::UpdateTileMappings { update } => format!(
            "tile-mappings resource {} regions {} ranges {}",
            update.resource.raw(),
            update.regions.len(),
            update.ranges.len()
        ),
        md::Command::CopyTileMappings { copy } => format!(
            "copy-tile-mappings {} -> {}",
            copy.source.raw(),
            copy.destination.raw()
        ),
        md::Command::CopyTiles {
            tiled_resource,
            buffer,
            flags,
            ..
        } => format!(
            "copy-tiles {} <- {} flags {flags:#x}",
            tiled_resource.raw(),
            buffer.raw()
        ),
        md::Command::UpdateTiles {
            destination,
            tile_region_size,
            data,
            flags,
            ..
        } => format!(
            "update-tiles {} tiles {} bytes {} flags {flags:#x}",
            destination.raw(),
            tile_region_size.tile_count().unwrap_or(0),
            data.len()
        ),
        md::Command::ResizeTilePool {
            tile_pool,
            new_size,
        } => format!("resize-tile-pool {} {new_size}", tile_pool.raw()),
        md::Command::TiledResourceBarrier { before, after } => format!(
            "tiled-resource-barrier {} -> {}",
            before.map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            after.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetMarker { label, data } => format!("marker \"{label}\" {data}"),
        md::Command::BeginEvent { label, data } => format!("begin-event \"{label}\" {data}"),
        md::Command::EndEvent => "end-event".to_owned(),
        md::Command::WriteSubresource {
            resource,
            subresource,
            data,
            ..
        } => format!(
            "write-subresource {}#{} bytes {}",
            resource.raw(),
            subresource,
            data.len()
        ),
        md::Command::AcquireKeyedMutex {
            resource,
            key,
            milliseconds,
        } => format!(
            "acquire-keyed-mutex {} key {key} timeout {milliseconds}",
            resource.raw()
        ),
        md::Command::ReleaseKeyedMutex { resource, key } => {
            format!("release-keyed-mutex {} key {key}", resource.raw())
        }
        md::Command::VideoDecoderBeginFrame {
            decoder,
            output_view,
            content_key,
        } => format!(
            "video-decoder-begin-frame {} view {} key-bytes {}",
            decoder.raw(),
            output_view.raw(),
            content_key.len()
        ),
        md::Command::VideoDecoderGetBuffer {
            decoder,
            buffer_type,
        } => format!(
            "video-decoder-get-buffer {} type {buffer_type}",
            decoder.raw()
        ),
        md::Command::VideoDecoderSubmitBuffers { decoder, buffers } => format!(
            "video-decoder-submit-buffers {} count {} bytes {}",
            decoder.raw(),
            buffers.len(),
            buffers
                .iter()
                .map(|buffer| buffer.contents.len())
                .sum::<usize>()
        ),
        md::Command::VideoDecoderReleaseBuffer {
            decoder,
            buffer_type,
        } => format!(
            "video-decoder-release-buffer {} type {buffer_type}",
            decoder.raw()
        ),
        md::Command::VideoDecoderEndFrame { decoder } => {
            format!("video-decoder-end-frame {}", decoder.raw())
        }
        md::Command::VideoProcessorSetOutputTargetRect {
            processor, enable, ..
        } => format!(
            "video-processor-output-target-rect {} enable {enable}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetOutputBackgroundColor {
            processor, ycbcr, ..
        } => format!(
            "video-processor-output-background-color {} ycbcr {ycbcr}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetOutputColorSpace {
            processor,
            color_space,
        } => format!(
            "video-processor-output-color-space {} {color_space:#x}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetOutputAlphaFillMode {
            processor,
            mode,
            stream_index,
        } => format!(
            "video-processor-output-alpha-fill-mode {} mode {mode} stream {stream_index}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetOutputConstriction {
            processor,
            enable,
            size,
        } => format!(
            "video-processor-output-constriction {} enable {enable} size {}x{}",
            processor.raw(),
            size.width,
            size.height
        ),
        md::Command::VideoProcessorSetOutputStereoMode { processor, enable } => format!(
            "video-processor-output-stereo-mode {} enable {enable}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamFrameFormat {
            processor,
            stream,
            format,
        } => format!(
            "video-processor-stream-frame-format {} stream {stream} format {format}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamColorSpace {
            processor,
            stream,
            color_space,
        } => format!(
            "video-processor-stream-color-space {} stream {stream} {color_space:#x}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamOutputRate {
            processor,
            stream,
            output_rate,
            repeat_frame,
            ..
        } => format!(
            "video-processor-stream-output-rate {} stream {stream} rate {output_rate} repeat {repeat_frame}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamSourceRect {
            processor,
            stream,
            enable,
            ..
        } => format!(
            "video-processor-stream-source-rect {} stream {stream} enable {enable}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamDestRect {
            processor,
            stream,
            enable,
            ..
        } => format!(
            "video-processor-stream-dest-rect {} stream {stream} enable {enable}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamAlpha {
            processor,
            stream,
            enable,
            alpha,
        } => format!(
            "video-processor-stream-alpha {} stream {stream} enable {enable} alpha {}",
            processor.raw(),
            format_f32(*alpha)
        ),
        md::Command::VideoProcessorSetStreamPalette {
            processor,
            stream,
            entries,
        } => format!(
            "video-processor-stream-palette {} stream {stream} entries {}",
            processor.raw(),
            entries.len()
        ),
        md::Command::VideoProcessorSetStreamPixelAspectRatio {
            processor,
            stream,
            enable,
            ..
        } => format!(
            "video-processor-stream-pixel-aspect-ratio {} stream {stream} enable {enable}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamLumaKey {
            processor,
            stream,
            enable,
            ..
        } => format!(
            "video-processor-stream-luma-key {} stream {stream} enable {enable}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamStereoFormat {
            processor,
            stream,
            enable,
            format,
            ..
        } => format!(
            "video-processor-stream-stereo-format {} stream {stream} enable {enable} format {format}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamAutoProcessingMode {
            processor,
            stream,
            enable,
        } => format!(
            "video-processor-stream-auto-processing {} stream {stream} enable {enable}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamFilter {
            processor,
            stream,
            filter,
            enable,
            level,
        } => format!(
            "video-processor-stream-filter {} stream {stream} filter {filter} enable {enable} level {level}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamRotation {
            processor,
            stream,
            enable,
            rotation,
        } => format!(
            "video-processor-stream-rotation {} stream {stream} enable {enable} rotation {rotation}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetOutputColorSpace1 {
            processor,
            color_space,
        } => format!(
            "video-processor-output-color-space1 {} {color_space}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetOutputShaderUsage {
            processor,
            shader_usage,
        } => format!(
            "video-processor-output-shader-usage {} {shader_usage}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamColorSpace1 {
            processor,
            stream,
            color_space,
        } => format!(
            "video-processor-stream-color-space1 {} stream {stream} {color_space}",
            processor.raw()
        ),
        md::Command::VideoProcessorSetStreamMirror {
            processor,
            stream,
            enable,
            flip_horizontal,
            flip_vertical,
        } => format!(
            "video-processor-stream-mirror {} stream {stream} enable {enable} horizontal {flip_horizontal} vertical {flip_vertical}",
            processor.raw()
        ),
        md::Command::VideoProcessorBlt {
            processor,
            output_view,
            output_frame,
            streams,
        } => format!(
            "video-processor-blt {} view {} frame {output_frame} streams {}",
            processor.raw(),
            output_view.raw(),
            streams.len()
        ),
        md::Command::VideoDecoderBeginFrame1 {
            decoder,
            output_view,
            content_key,
            histogram_offsets,
            histogram_buffers,
        } => format!(
            "video-decoder-begin-frame1 {} view {} key-bytes {} histograms {}",
            decoder.raw(),
            output_view.raw(),
            content_key.len(),
            histogram_offsets.len().min(histogram_buffers.len())
        ),
        md::Command::VideoDecoderSubmitBuffers1 { decoder, buffers } => format!(
            "video-decoder-submit-buffers1 {} count {} bytes {}",
            decoder.raw(),
            buffers.len(),
            buffers
                .iter()
                .map(|buffer| buffer.contents.len())
                .sum::<usize>()
        ),
        md::Command::VideoDecoderSubmitBuffers2 { decoder, buffers } => format!(
            "video-decoder-submit-buffers2 {} count {} bytes {}",
            decoder.raw(),
            buffers.len(),
            buffers
                .iter()
                .map(|buffer| buffer.contents.len())
                .sum::<usize>()
        ),
        md::Command::VideoDecoderExtension { decoder, extension } => format!(
            "video-decoder-extension {} function {} input-bytes {} resources {}",
            decoder.raw(),
            extension.function,
            extension.input.len(),
            extension.resources.len()
        ),
        md::Command::VideoDecoderEnableDownsampling {
            decoder,
            input_color_space,
            output,
            reference_frame_count,
        } => format!(
            "video-decoder-enable-downsampling {} color-space {input_color_space} output {}x{} format {} color-space {} refs {reference_frame_count}",
            decoder.raw(),
            output.width,
            output.height,
            output.format,
            output.color_space
        ),
        md::Command::VideoDecoderUpdateDownsampling { decoder, output } => format!(
            "video-decoder-update-downsampling {} output {}x{} format {} color-space {}",
            decoder.raw(),
            output.width,
            output.height,
            output.format,
            output.color_space
        ),
        md::Command::VideoProcessorSetOutputExtension {
            processor,
            guid,
            data,
        } => format!(
            "video-processor-output-extension {} guid {guid:02x?} bytes {}",
            processor.raw(),
            data.len()
        ),
        md::Command::VideoProcessorSetStreamExtension {
            processor,
            stream,
            guid,
            data,
        } => format!(
            "video-processor-stream-extension {} stream {stream} guid {guid:02x?} bytes {}",
            processor.raw(),
            data.len()
        ),
        md::Command::VideoProcessorSetOutputHdrMetadata {
            processor,
            metadata_type,
            data,
        } => format!(
            "video-processor-output-hdr-metadata {} type {metadata_type} bytes {}",
            processor.raw(),
            data.len()
        ),
        md::Command::VideoProcessorSetStreamHdrMetadata {
            processor,
            stream,
            metadata_type,
            data,
        } => format!(
            "video-processor-stream-hdr-metadata {} stream {stream} type {metadata_type} bytes {}",
            processor.raw(),
            data.len()
        ),
        md::Command::VideoCryptoNegotiateKeyExchange { session, data } => format!(
            "video-crypto-negotiate-key-exchange {} bytes {}",
            session.raw(),
            data.len()
        ),
        md::Command::VideoCryptoEncryptionBlt {
            session,
            source,
            destination,
            iv,
        } => format!(
            "video-crypto-encryption-blt {} {} -> {} iv-bytes {}",
            session.raw(),
            source.raw(),
            destination.raw(),
            iv.len()
        ),
        md::Command::VideoCryptoDecryptionBlt {
            session,
            source,
            destination,
            encrypted_block_info,
            content_key,
            iv,
        } => format!(
            "video-crypto-decryption-blt {} {} -> {} partial {} key-bytes {} iv-bytes {}",
            session.raw(),
            source.raw(),
            destination.raw(),
            encrypted_block_info.is_some(),
            content_key.len(),
            iv.len()
        ),
        md::Command::VideoCryptoStartSessionKeyRefresh {
            session,
            random_number_size,
        } => format!(
            "video-crypto-start-session-key-refresh {} bytes {random_number_size}",
            session.raw()
        ),
        md::Command::VideoCryptoFinishSessionKeyRefresh { session } => {
            format!("video-crypto-finish-session-key-refresh {}", session.raw())
        }
        md::Command::VideoCryptoGetEncryptionBltKey { session, key_size } => format!(
            "video-crypto-get-encryption-blt-key {} bytes {key_size}",
            session.raw()
        ),
        md::Command::VideoAuthNegotiateKeyExchange { channel, data } => format!(
            "video-auth-negotiate-key-exchange {} bytes {}",
            channel.raw(),
            data.len()
        ),
        md::Command::VideoAuthQuery {
            channel,
            input,
            output_size,
        } => format!(
            "video-auth-query {} input-bytes {} output-bytes {output_size}",
            channel.raw(),
            input.len()
        ),
        md::Command::VideoAuthConfigure { channel, input } => format!(
            "video-auth-configure {} input-bytes {}",
            channel.raw(),
            input.len()
        ),
    }
}
