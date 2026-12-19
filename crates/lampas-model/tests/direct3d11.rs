use lampas_core::{Architecture, CaptureEnvironment, ObjectId, OperatingSystem};
use lampas_model::ContentStage;
use lampas_model::direct3d::{Box3D, Present, Rect, SwapchainDesc, Viewport};
use lampas_model::direct3d11 as md;

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn round_trip(record: md::Record) {
    let encoded = record.encode().unwrap();
    let decoded = md::Record::decode(record.chunk_id(), &encoded).unwrap();
    assert_eq!(decoded, record);
}

fn sample_commands() -> Vec<md::Command> {
    vec![
        md::Command::SetInputLayout(Some(id(5))),
        md::Command::SetInputLayout(None),
        md::Command::SetVertexBuffers {
            start_slot: 1,
            slots: vec![
                Some(md::VertexBufferSlot {
                    resource: id(2),
                    offset: 4,
                    stride: 16,
                }),
                None,
            ],
        },
        md::Command::SetIndexBuffer {
            resource: Some(id(3)),
            format: 57,
            offset: 2,
        },
        md::Command::SetPrimitiveTopology(4),
        md::Command::SetShader {
            stage: md::ShaderStage::Vertex,
            shader: Some(id(6)),
            class_instances: vec![Some(id(60)), None],
        },
        md::Command::SetConstantBuffers {
            stage: md::ShaderStage::Pixel,
            start_slot: 0,
            buffers: vec![Some(id(4)), None],
        },
        md::Command::SetShaderResources {
            stage: md::ShaderStage::Compute,
            start_slot: 0,
            views: vec![Some(id(7))],
        },
        md::Command::SetSamplers {
            stage: md::ShaderStage::Vertex,
            start_slot: 1,
            samplers: vec![None, Some(id(8))],
        },
        md::Command::SetUnorderedAccessViews {
            start_slot: 0,
            views: vec![Some(id(9))],
            initial_counts: vec![u32::MAX],
        },
        md::Command::SetRenderTargets {
            render_targets: vec![Some(id(10)), None],
            depth_stencil: Some(id(11)),
        },
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets: Some(vec![Some(id(10))]),
            depth_stencil: None,
            uav_start_slot: 2,
            uavs: Some(vec![Some(id(9))]),
            initial_counts: vec![5],
        },
        md::Command::SetBlendState {
            state: Some(id(12)),
            factor: [0.1, 0.2, 0.3, 0.4],
            sample_mask: 0xffff_ffff,
        },
        md::Command::SetDepthStencilState {
            state: Some(id(13)),
            stencil_ref: 7,
        },
        md::Command::SetRasterizerState(Some(id(14))),
        md::Command::SetViewports(vec![Viewport {
            top_left_x: 1.0,
            top_left_y: 2.0,
            width: 64.0,
            height: 32.0,
            min_depth: 0.0,
            max_depth: 1.0,
        }]),
        md::Command::SetScissorRects(vec![Rect {
            left: 0,
            top: 0,
            right: 8,
            bottom: 8,
        }]),
        md::Command::ClearRenderTargetView {
            view: id(10),
            color: [0.25, 0.5, 0.75, 1.0],
        },
        md::Command::ClearDepthStencilView {
            view: id(11),
            flags: 1,
            depth: 0.5,
            stencil: 3,
        },
        md::Command::ClearUnorderedAccessViewUint {
            view: id(9),
            values: [1, 2, 3, 4],
        },
        md::Command::ClearUnorderedAccessViewFloat {
            view: id(9),
            values: [0.5, 0.25, 0.125, 1.0],
        },
        md::Command::Draw {
            vertex_count: 3,
            start_vertex: 0,
        },
        md::Command::DrawIndexed {
            index_count: 3,
            start_index: 0,
            base_vertex: -1,
        },
        md::Command::DrawInstanced {
            vertex_count_per_instance: 3,
            instance_count: 2,
            start_vertex: 0,
            start_instance: 0,
        },
        md::Command::DrawIndexedInstanced {
            index_count_per_instance: 3,
            instance_count: 2,
            start_index: 1,
            base_vertex: 2,
            start_instance: 3,
        },
        md::Command::Dispatch { x: 4, y: 2, z: 1 },
        md::Command::CopyResource {
            destination: id(2),
            source: id(3),
        },
        md::Command::CopySubresourceRegion {
            destination: id(2),
            destination_subresource: 0,
            destination_x: 1,
            destination_y: 2,
            destination_z: 0,
            source: id(3),
            source_subresource: 1,
            source_box: Some(Box3D {
                left: 0,
                top: 0,
                front: 0,
                right: 4,
                bottom: 4,
                back: 1,
            }),
        },
        md::Command::UpdateSubresource {
            destination: id(2),
            destination_subresource: 0,
            destination_box: None,
            data: vec![1, 2, 3, 4],
        },
        md::Command::MapWrite {
            resource: id(2),
            subresource: 0,
            map_type: 4,
            data: vec![5, 6, 7, 8],
        },
        md::Command::ResolveSubresource {
            destination: id(2),
            destination_subresource: 0,
            source: id(3),
            source_subresource: 0,
            format: 28,
        },
        md::Command::SetConstantBufferRanges {
            stage: md::ShaderStage::Geometry,
            start_slot: 1,
            buffers: vec![Some(id(4))],
            first_constants: vec![2],
            num_constants: vec![4],
        },
        md::Command::DrawAuto,
        md::Command::DrawInstancedIndirect {
            buffer: id(2),
            offset: 8,
        },
        md::Command::DrawIndexedInstancedIndirect {
            buffer: id(2),
            offset: 12,
        },
        md::Command::DispatchIndirect {
            buffer: id(2),
            offset: 16,
        },
        md::Command::SetStreamOutputTargets {
            targets: vec![
                Some(md::StreamOutputTarget {
                    buffer: id(2),
                    offset: 32,
                }),
                None,
            ],
        },
        md::Command::BeginQuery(id(30)),
        md::Command::EndQuery(id(30)),
        md::Command::SetPredication {
            predicate: Some(id(31)),
            value: true,
        },
        md::Command::SetPredication {
            predicate: None,
            value: false,
        },
        md::Command::CopyStructureCount {
            destination: id(2),
            destination_offset: 4,
            source: id(9),
        },
        md::Command::CopySubresourceRegion1 {
            destination: id(2),
            destination_subresource: 0,
            destination_x: 1,
            destination_y: 2,
            destination_z: 3,
            source: id(3),
            source_subresource: 1,
            source_box: Some(Box3D {
                left: 0,
                top: 0,
                front: 0,
                right: 4,
                bottom: 4,
                back: 2,
            }),
            copy_flags: 1,
        },
        md::Command::UpdateSubresource1 {
            destination: id(2),
            destination_subresource: 0,
            destination_box: Some(Box3D {
                left: 0,
                top: 0,
                front: 1,
                right: 2,
                bottom: 2,
                back: 2,
            }),
            data: vec![9, 8],
            copy_flags: 2,
        },
        md::Command::ClearView {
            view: id(10),
            color: [0.5, 0.25, 0.125, 1.0],
            rects: vec![Rect {
                left: 1,
                top: 2,
                right: 3,
                bottom: 4,
            }],
        },
        md::Command::DiscardResource(id(2)),
        md::Command::DiscardView {
            view: id(10),
            rects: vec![Rect {
                left: 0,
                top: 0,
                right: 2,
                bottom: 2,
            }],
        },
        md::Command::SetResourceMinLOD {
            resource: id(2),
            min_lod: 1.5,
        },
        md::Command::ExecuteCommandList {
            list: id(40),
            restore_state: true,
        },
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets: None,
            depth_stencil: None,
            uav_start_slot: 1,
            uavs: Some(vec![Some(id(9))]),
            initial_counts: vec![u32::MAX],
        },
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets: Some(vec![Some(id(10))]),
            depth_stencil: Some(id(11)),
            uav_start_slot: 0,
            uavs: None,
            initial_counts: Vec::new(),
        },
        md::Command::GenerateMips(id(7)),
        md::Command::ClearState,
        md::Command::Flush,
        md::Command::SwapDeviceContextState {
            state: id(41),
            previous: Some(id(42)),
        },
        md::Command::SignalFence {
            fence: id(42),
            value: 7,
        },
        md::Command::WaitFence {
            fence: id(42),
            value: 6,
        },
        md::Command::Flush1 { context_type: 2 },
        md::Command::SetHardwareProtectionState { enabled: true },
        md::Command::UpdateTileMappings {
            update: md::TileMappingUpdate {
                resource: id(2),
                regions: vec![md::TileMappingRegion {
                    start: md::TileCoordinate {
                        x: 1,
                        y: 2,
                        z: 3,
                        subresource: 4,
                    },
                    size: md::TileRegionSize {
                        num_tiles: 5,
                        use_box: true,
                        width: 6,
                        height: 7,
                        depth: 8,
                    },
                }],
                tile_pool: Some(id(9)),
                ranges: vec![md::TileMappingRange {
                    flags: 1,
                    tile_pool_start_offset: 2,
                    tile_count: 3,
                }],
                flags: 4,
            },
        },
        md::Command::CopyTileMappings {
            copy: md::TileMappingCopy {
                destination: id(2),
                destination_coordinate: md::TileCoordinate {
                    x: 3,
                    y: 4,
                    z: 5,
                    subresource: 6,
                },
                source: id(3),
                source_coordinate: md::TileCoordinate {
                    x: 7,
                    y: 8,
                    z: 9,
                    subresource: 10,
                },
                region_size: md::TileRegionSize {
                    num_tiles: 11,
                    use_box: false,
                    width: 12,
                    height: 13,
                    depth: 14,
                },
                flags: 15,
            },
        },
        md::Command::CopyTiles {
            tiled_resource: id(2),
            tile_region_start: md::TileCoordinate {
                x: 0,
                y: 1,
                z: 2,
                subresource: 3,
            },
            tile_region_size: md::TileRegionSize {
                num_tiles: 4,
                use_box: true,
                width: 1,
                height: 2,
                depth: 3,
            },
            buffer: id(3),
            buffer_start_offset: 65536,
            flags: 2,
        },
        md::Command::UpdateTiles {
            destination: id(2),
            tile_region_start: md::TileCoordinate {
                x: 1,
                y: 1,
                z: 0,
                subresource: 0,
            },
            tile_region_size: md::TileRegionSize {
                num_tiles: 1,
                use_box: false,
                width: 0,
                height: 0,
                depth: 0,
            },
            data: vec![1, 2, 3, 4],
            flags: 1,
        },
        md::Command::ResizeTilePool {
            tile_pool: id(9),
            new_size: 131072,
        },
        md::Command::TiledResourceBarrier {
            before: Some(id(2)),
            after: Some(id(7)),
        },
        md::Command::SetMarker {
            label: "mark".to_owned(),
            data: 5,
        },
        md::Command::BeginEvent {
            label: "pass".to_owned(),
            data: 6,
        },
        md::Command::EndEvent,
        md::Command::WriteSubresource {
            resource: id(2),
            subresource: 1,
            destination_box: Some(Box3D {
                left: 0,
                top: 1,
                front: 0,
                right: 2,
                bottom: 3,
                back: 1,
            }),
            data: vec![8, 9],
        },
        md::Command::AcquireKeyedMutex {
            resource: id(2),
            key: 11,
            milliseconds: 100,
        },
        md::Command::ReleaseKeyedMutex {
            resource: id(2),
            key: 12,
        },
        md::Command::VideoDecoderBeginFrame {
            decoder: id(60),
            output_view: id(61),
            content_key: vec![1, 2, 3, 4],
        },
        md::Command::VideoDecoderGetBuffer {
            decoder: id(60),
            buffer_type: 0,
        },
        md::Command::VideoDecoderSubmitBuffers {
            decoder: id(60),
            buffers: vec![md::VideoDecoderBuffer {
                desc: md::VideoDecoderBufferDesc {
                    buffer_type: 0,
                    buffer_index: 1,
                    data_offset: 2,
                    data_size: 3,
                    first_mb_address: 4,
                    mbs_in_buffer: 5,
                    width: 8,
                    height: 8,
                    stride: 8,
                    reserved_bits: 6,
                    iv: vec![7, 8],
                    partial_encryption: true,
                    encrypted_block_info: md::EncryptedBlockInfo {
                        encrypted_bytes_at_beginning: 1,
                        bytes_in_skip_pattern: 2,
                        bytes_in_encrypt_pattern: 3,
                    },
                },
                contents: vec![9, 10, 11],
            }],
        },
        md::Command::VideoDecoderReleaseBuffer {
            decoder: id(60),
            buffer_type: 0,
        },
        md::Command::VideoDecoderEndFrame { decoder: id(60) },
        md::Command::VideoProcessorSetOutputTargetRect {
            processor: id(62),
            enable: true,
            rect: Some(Rect {
                left: 1,
                top: 2,
                right: 3,
                bottom: 4,
            }),
        },
        md::Command::VideoProcessorSetOutputBackgroundColor {
            processor: id(62),
            ycbcr: true,
            color: md::VideoColor {
                components: [0.1, 0.2, 0.3, 0.4],
            },
        },
        md::Command::VideoProcessorSetOutputColorSpace {
            processor: id(62),
            color_space: 0x1234_5678,
        },
        md::Command::VideoProcessorSetOutputAlphaFillMode {
            processor: id(62),
            mode: 2,
            stream_index: 1,
        },
        md::Command::VideoProcessorSetOutputConstriction {
            processor: id(62),
            enable: true,
            size: md::VideoSize {
                width: 16,
                height: 8,
            },
        },
        md::Command::VideoProcessorSetOutputStereoMode {
            processor: id(62),
            enable: false,
        },
        md::Command::VideoProcessorSetStreamFrameFormat {
            processor: id(62),
            stream: 0,
            format: 1,
        },
        md::Command::VideoProcessorSetStreamColorSpace {
            processor: id(62),
            stream: 0,
            color_space: 0xabcd_ef01,
        },
        md::Command::VideoProcessorSetStreamOutputRate {
            processor: id(62),
            stream: 0,
            output_rate: 2,
            repeat_frame: true,
            custom_rate: Some(md::Rational {
                numerator: 24,
                denominator: 1,
            }),
        },
        md::Command::VideoProcessorSetStreamSourceRect {
            processor: id(62),
            stream: 0,
            enable: true,
            rect: None,
        },
        md::Command::VideoProcessorSetStreamDestRect {
            processor: id(62),
            stream: 0,
            enable: false,
            rect: Some(Rect {
                left: 0,
                top: 0,
                right: 8,
                bottom: 8,
            }),
        },
        md::Command::VideoProcessorSetStreamAlpha {
            processor: id(62),
            stream: 0,
            enable: true,
            alpha: 0.5,
        },
        md::Command::VideoProcessorSetStreamPalette {
            processor: id(62),
            stream: 0,
            entries: vec![1, 2, 3],
        },
        md::Command::VideoProcessorSetStreamPixelAspectRatio {
            processor: id(62),
            stream: 0,
            enable: true,
            source_rate: Some(md::Rational {
                numerator: 1,
                denominator: 1,
            }),
            destination_rate: None,
        },
        md::Command::VideoProcessorSetStreamLumaKey {
            processor: id(62),
            stream: 0,
            enable: true,
            lower: 0.1,
            upper: 0.9,
        },
        md::Command::VideoProcessorSetStreamStereoFormat {
            processor: id(62),
            stream: 0,
            enable: true,
            format: 1,
            left_view_frame0: true,
            base_view_frame0: false,
            flip_mode: 2,
            mono_offset: -3,
        },
        md::Command::VideoProcessorSetStreamAutoProcessingMode {
            processor: id(62),
            stream: 0,
            enable: true,
        },
        md::Command::VideoProcessorSetStreamFilter {
            processor: id(62),
            stream: 0,
            filter: 4,
            enable: true,
            level: 7,
        },
        md::Command::VideoProcessorSetStreamRotation {
            processor: id(62),
            stream: 0,
            enable: true,
            rotation: 1,
        },
        md::Command::VideoProcessorSetOutputColorSpace1 {
            processor: id(62),
            color_space: 12,
        },
        md::Command::VideoProcessorSetOutputShaderUsage {
            processor: id(62),
            shader_usage: true,
        },
        md::Command::VideoProcessorSetStreamColorSpace1 {
            processor: id(62),
            stream: 0,
            color_space: 12,
        },
        md::Command::VideoProcessorSetStreamMirror {
            processor: id(62),
            stream: 0,
            enable: true,
            flip_horizontal: true,
            flip_vertical: false,
        },
        md::Command::VideoProcessorBlt {
            processor: id(62),
            output_view: id(63),
            output_frame: 5,
            streams: vec![md::VideoProcessorStream {
                enable: true,
                output_index: 0,
                input_frame_or_field: 1,
                past_frames: vec![id(64)],
                input_surface: Some(id(65)),
                future_frames: vec![id(66)],
                past_frames_right: vec![id(67)],
                input_surface_right: Some(id(68)),
                future_frames_right: vec![id(69)],
            }],
        },
        md::Command::VideoDecoderBeginFrame1 {
            decoder: id(60),
            output_view: id(61),
            content_key: vec![1, 2],
            histogram_offsets: vec![0, 256],
            histogram_buffers: vec![Some(id(64)), None],
        },
        md::Command::VideoDecoderSubmitBuffers1 {
            decoder: id(60),
            buffers: vec![md::VideoDecoderBuffer1 {
                desc: md::VideoDecoderBufferDesc1 {
                    buffer_type: 1,
                    data_offset: 2,
                    data_size: 3,
                    iv: vec![4, 5],
                    sub_sample_mapping: vec![md::VideoSubSampleMappingBlock {
                        clear_size: 6,
                        encrypted_size: 7,
                    }],
                },
                contents: vec![8, 9],
            }],
        },
        md::Command::VideoDecoderSubmitBuffers2 {
            decoder: id(60),
            buffers: vec![md::VideoDecoderBuffer2 {
                desc: md::VideoDecoderBufferDesc2 {
                    desc1: md::VideoDecoderBufferDesc1 {
                        buffer_type: 2,
                        data_offset: 3,
                        data_size: 4,
                        iv: vec![5, 6],
                        sub_sample_mapping: vec![md::VideoSubSampleMappingBlock {
                            clear_size: 7,
                            encrypted_size: 8,
                        }],
                    },
                    encrypted_stripe_blocks: 9,
                    clear_stripe_blocks: 10,
                },
                contents: vec![11, 12],
            }],
        },
        md::Command::VideoDecoderExtension {
            decoder: id(60),
            extension: md::VideoDecoderExtension {
                function: 3,
                input: vec![4, 5, 6],
                output_size: 16,
                resources: vec![Some(id(2)), None],
            },
        },
        md::Command::VideoDecoderEnableDownsampling {
            decoder: id(60),
            input_color_space: 12,
            output: md::VideoSampleDesc {
                width: 8,
                height: 4,
                format: 103,
                color_space: 13,
            },
            reference_frame_count: 4,
        },
        md::Command::VideoDecoderUpdateDownsampling {
            decoder: id(60),
            output: md::VideoSampleDesc {
                width: 4,
                height: 2,
                format: 103,
                color_space: 14,
            },
        },
        md::Command::VideoProcessorSetOutputExtension {
            processor: id(62),
            guid: [1; 16],
            data: vec![2, 3],
        },
        md::Command::VideoProcessorSetStreamExtension {
            processor: id(62),
            stream: 1,
            guid: [4; 16],
            data: vec![5, 6],
        },
        md::Command::VideoProcessorSetOutputHdrMetadata {
            processor: id(62),
            metadata_type: 1,
            data: vec![7; 28],
        },
        md::Command::VideoProcessorSetStreamHdrMetadata {
            processor: id(62),
            stream: 2,
            metadata_type: 2,
            data: vec![8; 4],
        },
        md::Command::VideoCryptoNegotiateKeyExchange {
            session: id(70),
            data: vec![1, 2, 3],
        },
        md::Command::VideoCryptoEncryptionBlt {
            session: id(70),
            source: id(2),
            destination: id(3),
            iv: vec![4, 5],
        },
        md::Command::VideoCryptoDecryptionBlt {
            session: id(70),
            source: id(3),
            destination: id(2),
            encrypted_block_info: Some(md::EncryptedBlockInfo {
                encrypted_bytes_at_beginning: 1,
                bytes_in_skip_pattern: 2,
                bytes_in_encrypt_pattern: 3,
            }),
            content_key: vec![6, 7],
            iv: vec![8, 9],
        },
        md::Command::VideoCryptoDecryptionBlt {
            session: id(70),
            source: id(3),
            destination: id(2),
            encrypted_block_info: None,
            content_key: Vec::new(),
            iv: Vec::new(),
        },
        md::Command::VideoCryptoStartSessionKeyRefresh {
            session: id(70),
            random_number_size: 16,
        },
        md::Command::VideoCryptoFinishSessionKeyRefresh { session: id(70) },
        md::Command::VideoCryptoGetEncryptionBltKey {
            session: id(70),
            key_size: 32,
        },
        md::Command::VideoAuthNegotiateKeyExchange {
            channel: id(71),
            data: vec![10, 11],
        },
        md::Command::VideoAuthQuery {
            channel: id(71),
            input: vec![12, 13],
            output_size: 24,
        },
        md::Command::VideoAuthConfigure {
            channel: id(71),
            input: vec![14, 15],
        },
    ]
}

#[test]
fn direct3d11_content_records_round_trip() {
    round_trip(md::Record::ContentBlocks {
        frame: 2,
        stage: ContentStage::Start,
        resource: id(4),
        data_len: 65 << 10,
        keys: vec![[7; 16], [8; 16]],
    });
    round_trip(md::Record::ContentReuse(lampas_model::ContentReuse {
        frame: 2,
        stage: ContentStage::End,
        resource: id(4),
        source: lampas_model::ContentSource::new(2, ContentStage::Start),
    }));
    round_trip(md::Record::ContentPart {
        frame: 2,
        stage: ContentStage::End,
        resource: id(4),
        offset: 8,
        total: 40,
        data: vec![5; 8],
    });
    round_trip(md::Record::ContentPartBlocks {
        frame: 2,
        stage: ContentStage::End,
        resource: id(4),
        offset: 8,
        total: 130,
        data_len: 65 << 10,
        keys: vec![[7; 16], [8; 16]],
    });
    round_trip(md::Record::ContentPartReuse(
        lampas_model::ContentPartReuse {
            frame: 2,
            stage: ContentStage::End,
            resource: id(4),
            offset: 0,
            len: 8,
            total: 40,
            source: lampas_model::ContentSource::new(2, ContentStage::Start),
        },
    ));
    round_trip(md::Record::ContentStats {
        frame: 2,
        stats: lampas_model::ContentCaptureStats {
            captured: 1,
            captured_bytes: 40,
            skipped: 2,
            skipped_bytes: 20,
            reused: 1,
            reused_bytes: 40,
        },
    });
}

#[test]
fn direct3d11_records_round_trip_every_variant() {
    let buffer = md::ResourceDesc {
        kind: md::ResourceKind::Buffer(md::BufferDesc {
            byte_width: 64,
            usage: 0,
            bind_flags: 1,
            cpu_access_flags: 0,
            misc_flags: 0,
            structure_byte_stride: 0,
        }),
        initial: Some(vec![1, 2, 3, 4]),
    };
    let texture = md::ResourceDesc {
        kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
            width: 16,
            height: 8,
            mip_levels: 3,
            array_size: 2,
            format: 28,
            sample_count: 1,
            sample_quality: 0,
            usage: 0,
            bind_flags: 0x28,
            cpu_access_flags: 0,
            misc_flags: 0,
            layout: md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE,
        }),
        initial: None,
    };
    let input_layout = md::InputLayout {
        elements: vec![md::InputElement {
            semantic_name: "POSITION".to_owned(),
            semantic_index: 0,
            format: 6,
            input_slot: 0,
            aligned_byte_offset: 0,
            input_slot_class: 0,
            instance_data_step_rate: 0,
        }],
        shader_bytecode: vec![9, 8, 7],
    };
    let states = [
        md::StateObject::Rasterizer(md::RasterizerDesc {
            fill_mode: 3,
            cull_mode: 3,
            front_counter_clockwise: false,
            depth_bias: 1,
            depth_bias_clamp: 0.0,
            slope_scaled_depth_bias: 0.0,
            depth_clip_enable: true,
            scissor_enable: false,
            multisample_enable: false,
            antialiased_line_enable: false,
            forced_sample_count: 4,
            conservative_raster: 1,
        }),
        md::StateObject::DepthStencil(md::DepthStencilDesc {
            depth_enable: true,
            depth_write_mask: 1,
            depth_func: 4,
            stencil_enable: false,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            front_face: md::StencilOpDesc {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 1,
                stencil_pass_op: 1,
                stencil_func: 8,
            },
            back_face: md::StencilOpDesc {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 1,
                stencil_pass_op: 1,
                stencil_func: 8,
            },
        }),
        md::StateObject::Blend(Box::new(md::BlendDesc {
            alpha_to_coverage_enable: false,
            independent_blend_enable: false,
            render_targets: [md::RenderTargetBlendDesc {
                blend_enable: false,
                src_blend: 1,
                dest_blend: 1,
                blend_op: 1,
                src_blend_alpha: 1,
                dest_blend_alpha: 1,
                blend_op_alpha: 1,
                render_target_write_mask: 15,
                logic_op_enable: true,
                logic_op: 3,
            }; 8],
        })),
        md::StateObject::Sampler(md::SamplerDesc {
            filter: 21,
            address_u: 1,
            address_v: 1,
            address_w: 2,
            mip_lod_bias: 0.0,
            max_anisotropy: 4,
            comparison_func: 8,
            border_color: [0.0, 0.0, 0.0, 0.0],
            min_lod: 0.0,
            max_lod: 16.0,
        }),
    ];
    round_trip(md::Record::CaptureInfo(md::CaptureInfo {
        tool_version: "0.1.0".to_owned(),
        feature_level: 0xb000,
        executable: "probe.exe".to_owned(),
        started_unix_seconds: 10,
        process_id: 20,
    }));
    round_trip(md::Record::CaptureEnvironment(CaptureEnvironment {
        os: OperatingSystem::Windows,
        architecture: Architecture::X86_64,
        machine: Some("workstation".to_owned()),
        device: None,
    }));
    round_trip(md::Record::Device(md::DeviceInfo {
        name: "GPU".to_owned(),
        adapter_luid: 0x1234,
        feature_level: 0xb000,
    }));
    round_trip(md::Record::Resource {
        id: id(1),
        resource: buffer,
    });
    round_trip(md::Record::ObjectNamed {
        id: id(1),
        name: "scene-buffer".to_owned(),
    });
    round_trip(md::Record::Resource {
        id: id(2),
        resource: texture,
    });
    round_trip(md::Record::Resource {
        id: id(30),
        resource: md::ResourceDesc {
            kind: md::ResourceKind::Texture1D(md::Texture1DDesc {
                width: 32,
                mip_levels: 2,
                array_size: 3,
                format: 28,
                usage: 0,
                bind_flags: 8,
                cpu_access_flags: 0,
                misc_flags: 0,
            }),
            initial: Some(vec![7, 8]),
        },
    });
    round_trip(md::Record::Resource {
        id: id(31),
        resource: md::ResourceDesc {
            kind: md::ResourceKind::Texture3D(md::Texture3DDesc {
                width: 4,
                height: 4,
                depth: 2,
                mip_levels: 2,
                format: 28,
                usage: 0,
                bind_flags: 8,
                cpu_access_flags: 0,
                misc_flags: 0,
                layout: md::TEXTURE_LAYOUT_ROW_MAJOR,
            }),
            initial: None,
        },
    });
    round_trip(md::Record::Resource {
        id: id(32),
        resource: md::ResourceDesc {
            kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
                width: 16,
                height: 16,
                mip_levels: 1,
                array_size: 2,
                format: 28,
                sample_count: 4,
                sample_quality: 0,
                usage: 0,
                bind_flags: 32,
                cpu_access_flags: 0,
                misc_flags: 0,
                layout: 0,
            }),
            initial: None,
        },
    });
    round_trip(md::Record::Shader {
        id: id(3),
        shader: md::Shader {
            stage: md::ShaderStage::Pixel,
            bytecode: vec![4, 5, 6],
            stream_output: None,
            class_linkage: None,
        },
    });
    round_trip(md::Record::Shader {
        id: id(4),
        shader: md::Shader {
            stage: md::ShaderStage::Geometry,
            bytecode: vec![7, 8, 9],
            stream_output: Some(md::StreamOutputDeclaration {
                elements: vec![md::StreamOutputElement {
                    stream: 0,
                    semantic_name: "COLOR".to_owned(),
                    semantic_index: 0,
                    start_component: 0,
                    component_count: 4,
                    output_slot: 0,
                }],
                strides: vec![16],
                rasterized_stream: 0xffff_ffff,
            }),
            class_linkage: Some(id(50)),
        },
    });
    round_trip(md::Record::Shader {
        id: id(5),
        shader: md::Shader {
            stage: md::ShaderStage::Hull,
            bytecode: vec![1, 2],
            stream_output: None,
            class_linkage: None,
        },
    });
    round_trip(md::Record::Shader {
        id: id(6),
        shader: md::Shader {
            stage: md::ShaderStage::Domain,
            bytecode: vec![3, 4],
            stream_output: None,
            class_linkage: None,
        },
    });
    round_trip(md::Record::Query {
        id: id(30),
        desc: md::QueryDesc {
            query: 4,
            misc_flags: 1,
            context_type: 2,
        },
        predicate: false,
    });
    round_trip(md::Record::Query {
        id: id(31),
        desc: md::QueryDesc {
            query: 5,
            misc_flags: 0,
            context_type: 0,
        },
        predicate: true,
    });
    round_trip(md::Record::QueryResult {
        frame: 1,
        result: md::QueryResult {
            query: id(30),
            query_type: 2,
            event: 2,
            data: vec![1, 2, 3, 4, 5, 6, 7, 8],
        },
    });
    round_trip(md::Record::Counter {
        id: id(33),
        desc: md::CounterDesc {
            counter: 0x4000_0000,
            misc_flags: 1,
        },
    });
    round_trip(md::Record::ContextState {
        id: id(34),
        desc: md::ContextStateDesc {
            flags: 1,
            feature_levels: vec![0xb000, 0xb100],
            sdk_version: 7,
            emulated_interface: Some([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]),
            chosen_feature_level: 0xb100,
        },
    });
    round_trip(md::Record::Fence {
        id: id(35),
        desc: md::FenceDesc {
            initial_value: 9,
            flags: 2,
            shared: true,
        },
    });
    round_trip(md::Record::TileOperation {
        frame: 0,
        operation: md::TileOperation::Update(md::TileMappingUpdate {
            resource: id(2),
            regions: vec![md::TileMappingRegion {
                start: md::TileCoordinate {
                    x: 1,
                    y: 2,
                    z: 3,
                    subresource: 4,
                },
                size: md::TileRegionSize {
                    num_tiles: 1,
                    use_box: false,
                    width: 0,
                    height: 0,
                    depth: 0,
                },
            }],
            tile_pool: Some(id(9)),
            ranges: vec![md::TileMappingRange {
                flags: 0,
                tile_pool_start_offset: 0,
                tile_count: 1,
            }],
            flags: 0,
        }),
    });
    round_trip(md::Record::TileOperation {
        frame: 2,
        operation: md::TileOperation::Resize {
            tile_pool: id(9),
            new_size: 8 * 65536,
        },
    });
    round_trip(md::Record::TileOperation {
        frame: 1,
        operation: md::TileOperation::Copy(md::TileMappingCopy {
            destination: id(2),
            destination_coordinate: md::TileCoordinate {
                x: 0,
                y: 0,
                z: 0,
                subresource: 0,
            },
            source: id(3),
            source_coordinate: md::TileCoordinate {
                x: 1,
                y: 0,
                z: 0,
                subresource: 0,
            },
            region_size: md::TileRegionSize {
                num_tiles: 1,
                use_box: true,
                width: 1,
                height: 1,
                depth: 1,
            },
            flags: 1,
        }),
    });
    round_trip(md::Record::CommandList {
        id: id(40),
        list: md::CommandList {
            origin: 9,
            restore_state: true,
            commands: vec![md::Command::ClearState, md::Command::Flush],
        },
    });
    round_trip(md::Record::InputLayout {
        id: id(4),
        layout: input_layout,
    });
    round_trip(md::Record::View {
        id: id(5),
        view: md::View {
            resource: id(2),
            kind: md::ViewKind::ShaderResource,
            desc: md::ViewDesc {
                format: 28,
                dimension: 5,
                most_detailed_mip: 0,
                mip_levels: 1,
                first_array_slice: 0,
                array_size: 1,
                plane_slice: 1,
                ..Default::default()
            },
        },
    });
    for (index, state) in states.into_iter().enumerate() {
        round_trip(md::Record::State {
            id: id(10 + index as u32),
            state,
        });
    }
    round_trip(md::Record::ClassLinkage { id: id(50) });
    round_trip(md::Record::ClassInstance {
        id: id(51),
        linkage: id(50),
        desc: md::ClassInstanceDesc::Named {
            name: "MyClass".to_owned(),
            index: 2,
        },
    });
    round_trip(md::Record::ClassInstance {
        id: id(52),
        linkage: id(50),
        desc: md::ClassInstanceDesc::Created {
            name: "MyType".to_owned(),
            constant_buffer_offset: 1,
            constant_vector_offset: 2,
            texture_offset: 3,
            sampler_offset: 4,
        },
    });
    round_trip(md::Record::Swapchain {
        id: id(20),
        swapchain: SwapchainDesc {
            width: 64,
            height: 64,
            format: 28,
            stereo: false,
            sample_count: 1,
            sample_quality: 0,
            buffer_usage: 32,
            buffer_count: 2,
            scaling: 0,
            swap_effect: 0,
            alpha_mode: 0,
            flags: 0,
        },
    });
    round_trip(md::Record::SwapchainResized {
        id: id(20),
        swapchain: SwapchainDesc {
            width: 128,
            height: 96,
            format: 28,
            stereo: false,
            sample_count: 1,
            sample_quality: 0,
            buffer_usage: 32,
            buffer_count: 3,
            scaling: 0,
            swap_effect: 0,
            alpha_mode: 0,
            flags: 0,
        },
    });
    round_trip(md::Record::FrameBegin(1));
    for command in sample_commands() {
        round_trip(md::Record::Commands {
            frame: 1,
            commands: vec![command],
        });
    }
    round_trip(md::Record::Present {
        frame: 1,
        present: Present {
            swapchain: id(20),
            image_index: 0,
            image: id(2),
            sync_interval: 0,
            flags: 0,
        },
    });
    round_trip(md::Record::FrameEnd(1));
    round_trip(md::Record::Content {
        frame: 1,
        stage: ContentStage::End,
        resource: id(2),
        data: vec![1, 2, 3],
    });
    round_trip(md::Record::Blocker("blocked".to_owned()));
    round_trip(md::Record::Warning("warning".to_owned()));
    round_trip(md::Record::DebugFile(lampas_model::direct3d::DebugFile {
        path: "shaders/debug.pdb".to_owned(),
        data: vec![5, 6, 7, 8],
    }));
    let guid = [7u8; 16];
    let decoder_desc = md::VideoDecoderDesc {
        guid,
        sample_width: 16,
        sample_height: 8,
        output_format: 103,
    };
    let decoder_config = md::VideoDecoderConfig {
        bitstream_encryption: guid,
        mb_control_encryption: [8u8; 16],
        residual_difference_encryption: [9u8; 16],
        bitstream_raw: 1,
        mb_control_raster_order: 2,
        residual_difference_host: 3,
        spatial_residual8: 4,
        residual8_subtraction: 5,
        spatial_host8_or9_clipping: 6,
        spatial_residual_interleaved: 7,
        intra_residual_unsigned: 8,
        residual_difference_accelerator: 9,
        host_inverse_scan: 10,
        specific_idct: 11,
        grouped_coefficients: 12,
        min_render_target_buff_count: 2,
        decoder_specific: 3,
    };
    let enumerator_desc = md::VideoProcessorContentDesc {
        input_frame_format: 0,
        input_frame_rate: md::Rational {
            numerator: 30,
            denominator: 1,
        },
        input_width: 16,
        input_height: 8,
        output_frame_rate: md::Rational {
            numerator: 60,
            denominator: 1,
        },
        output_width: 32,
        output_height: 16,
        usage: 2,
    };
    for object in [
        md::VideoObject::Decoder {
            desc: decoder_desc,
            config: decoder_config,
        },
        md::VideoObject::ProcessorEnumerator(enumerator_desc),
        md::VideoObject::Processor {
            enumerator: id(70),
            rate_conversion_index: 1,
        },
        md::VideoObject::DecoderOutputView {
            resource: id(2),
            desc: md::VideoDecoderOutputViewDesc {
                decode_profile: guid,
                view_dimension: 1,
                array_slice: 2,
            },
        },
        md::VideoObject::ProcessorInputView {
            resource: id(2),
            enumerator: id(70),
            desc: md::VideoProcessorInputViewDesc {
                fourcc: 0,
                view_dimension: 1,
                mip_slice: 2,
                array_slice: 3,
            },
        },
        md::VideoObject::ProcessorOutputView {
            resource: id(2),
            enumerator: id(70),
            desc: md::VideoProcessorOutputViewDesc {
                view_dimension: 2,
                mip_slice: 0,
                first_array_slice: 1,
                array_size: 2,
            },
        },
        md::VideoObject::CryptoSession {
            crypto_type: [10; 16],
            decoder_profile: Some([11; 16]),
            key_exchange_type: [12; 16],
        },
        md::VideoObject::CryptoSession {
            crypto_type: [13; 16],
            decoder_profile: None,
            key_exchange_type: [14; 16],
        },
        md::VideoObject::AuthenticatedChannel { channel_type: 2 },
    ] {
        round_trip(md::Record::Video { id: id(70), object });
    }
}

#[test]
fn direct3d11_fault_record_round_trips_removed_reason() {
    let report = lampas_model::direct3d::D3dFaultReport {
        frame: Some(2),
        event: Some(5),
        operation: "Present".to_owned(),
        reason: 0x887A_0006_u32 as i32,
        device_state: 3,
        breadcrumbs: Vec::new(),
        page_fault: None,
        debug_messages: vec![lampas_model::direct3d::D3dDebugMessage {
            frame: Some(2),
            event: Some(5),
            severity: 2,
            category: 7,
            id: 42,
            description: "debug message".to_owned(),
        }],
        call_stack: Default::default(),
    };
    let record = md::Record::Fault(report.clone());
    assert_eq!(record.chunk_id(), lampas_format::ids::D3D11_FAULT);
    let bytes = record.encode().unwrap();
    let decoded = md::Record::decode(lampas_format::ids::D3D11_FAULT, &bytes).unwrap();
    assert_eq!(decoded, md::Record::Fault(report));
    round_trip(md::Record::Fault(Default::default()));
    let message = md::Record::Diagnostic(lampas_model::DiagnosticMessage {
        frame: Some(1),
        event: Some(3),
        recording: None,
        command: None,
        severity: lampas_model::DiagnosticSeverity::Warning,
        category: "state-getting".to_owned(),
        id: "43".to_owned(),
        message: "application debug message".to_owned(),
    });
    assert_eq!(message.chunk_id(), lampas_format::ids::DIAGNOSTIC);
    round_trip(message);
}

#[test]
fn direct3d11_typeless_depth_resources_decode_as_depth_formats() {
    let texture = |format, bind_flags| {
        md::ResourceKind::Texture2D(md::Texture2DDesc {
            width: 8,
            height: 8,
            mip_levels: 1,
            array_size: 1,
            format,
            sample_count: 1,
            sample_quality: 0,
            usage: 0,
            bind_flags,
            cpu_access_flags: 0,
            misc_flags: 0,
            layout: md::TEXTURE_LAYOUT_UNDEFINED,
        })
    };
    assert_eq!(
        texture(39, md::BIND_DEPTH_STENCIL).pixel_format(),
        Some(lampas_image::PixelFormat::D32Sfloat)
    );
    assert_eq!(
        texture(39, 0).pixel_format(),
        Some(lampas_image::PixelFormat::R32Sfloat)
    );
    assert_eq!(
        texture(53, md::BIND_DEPTH_STENCIL).pixel_format(),
        Some(lampas_image::PixelFormat::D16Unorm)
    );
    assert_eq!(
        texture(53, 0).pixel_format(),
        Some(lampas_image::PixelFormat::R16Sfloat)
    );
}
