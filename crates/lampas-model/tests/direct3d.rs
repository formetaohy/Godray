use lampas_core::binary::Writer;
use lampas_core::{Architecture, CaptureEnvironment, ObjectId, OperatingSystem};
use lampas_model::ContentStage;
use lampas_model::Error;
use lampas_model::direct3d as md;

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn round_trip(record: md::Record) {
    let encoded = record.encode().unwrap();
    let decoded = md::Record::decode(record.chunk_id(), &encoded).unwrap();
    assert_eq!(decoded, record);
}

fn buffer_resource(
    name: &str,
    size: u64,
    heap: md::HeapType,
    initial_state: u32,
) -> md::ResourceDesc {
    md::ResourceDesc {
        name: name.to_owned(),
        heap,
        heap_flags: 0,
        alignment: 64,
        flags: 0,
        initial_state,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: None,
        kind: md::ResourceKind::Buffer { size },
        placement: md::ResourcePlacement::Committed,
    }
}

fn texture_resource() -> md::ResourceDesc {
    md::ResourceDesc {
        name: "color".to_owned(),
        heap: md::HeapType::Default,
        heap_flags: 0,
        alignment: 0,
        flags: 0x1,
        initial_state: 0x4,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: Some(md::ResourceClear::Color {
            format: 28,
            value: [0.25, 0.5, 0.75, 1.0],
        }),
        kind: md::ResourceKind::Texture(md::TextureDesc {
            dimension: md::TextureDimension::Texture2D,
            width: 64,
            height: 32,
            depth_or_array_size: 2,
            mip_levels: 3,
            format: 28,
            sample_count: 1,
            sample_quality: 0,
            layout: 0,
            layout_guid: None,
            sampler_feedback_mip_region: [0, 0, 0],
        }),
        placement: md::ResourcePlacement::Committed,
    }
}

fn graphics_pipeline() -> md::PipelineDesc {
    md::PipelineDesc::Graphics(Box::new(md::GraphicsPipeline {
        root_signature: Some(id(8)),
        vs: vec![1, 2, 3, 4],
        ps: vec![5, 6, 7, 8],
        ds: vec![],
        hs: vec![],
        gs: vec![],
        stream_output: md::StreamOutput {
            entries: vec![md::StreamOutputEntry {
                stream: 0,
                semantic_name: "SV_Position".to_owned(),
                semantic_index: 0,
                start_component: 0,
                component_count: 4,
                output_slot: 0,
            }],
            buffer_strides: vec![16],
            rasterized_stream: 0,
        },
        blend_state: md::BlendDesc {
            alpha_to_coverage_enable: false,
            independent_blend_enable: true,
            render_targets: [md::RenderTargetBlend {
                blend_enable: true,
                logic_op_enable: false,
                src_blend: 5,
                dest_blend: 6,
                blend_op: 1,
                src_blend_alpha: 5,
                dest_blend_alpha: 6,
                blend_op_alpha: 1,
                logic_op: 1,
                render_target_write_mask: 0xf,
            }; 8],
        },
        sample_mask: 0xffff_ffff,
        rasterizer_state: md::RasterizerDesc {
            fill_mode: 3,
            cull_mode: 1,
            front_counter_clockwise: false,
            depth_bias: 0,
            depth_bias_clamp: 0.0,
            slope_scaled_depth_bias: 0.0,
            depth_clip_enable: true,
            multisample_enable: false,
            antialiased_line_enable: false,
            forced_sample_count: 0,
            conservative_raster: 0,
        },
        depth_stencil_state: md::DepthStencilDesc {
            depth_enable: false,
            depth_write_mask: 0,
            depth_func: 8,
            stencil_enable: false,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            front_face: md::DepthStencilOp {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 1,
                stencil_pass_op: 1,
                stencil_func: 8,
            },
            back_face: md::DepthStencilOp {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 1,
                stencil_pass_op: 1,
                stencil_func: 8,
            },
        },
        input_layout: vec![md::InputElement {
            semantic_name: "POSITION".to_owned(),
            semantic_index: 0,
            format: 28,
            input_slot: 0,
            aligned_byte_offset: 0,
            input_slot_class: 0,
            instance_data_step_rate: 0,
        }],
        ib_strip_cut_value: 0,
        primitive_topology_type: 3,
        num_render_targets: 1,
        rtv_formats: [28, 0, 0, 0, 0, 0, 0, 0],
        dsv_format: 0,
        sample_count: 1,
        sample_quality: 0,
        node_mask: 0,
        cached_pso: vec![9, 10],
        flags: 0,
    }))
}

fn all_commands() -> Vec<md::Command> {
    use md::Command;
    let descriptor = md::DescriptorRef {
        heap: id(20),
        index: 3,
    };
    vec![
        Command::CopyBufferRegion {
            destination: id(1),
            destination_offset: 16,
            source: id(2),
            source_offset: 32,
            size: 64,
        },
        Command::Barrier(md::ResourceBarrier::Transition {
            resource: id(1),
            subresource: u32::MAX,
            before: 0,
            after: 8,
            flags: 1,
        }),
        Command::Barrier(md::ResourceBarrier::Uav {
            resource: Some(id(1)),
        }),
        Command::Barrier(md::ResourceBarrier::Aliasing {
            before: Some(id(1)),
            after: None,
        }),
        Command::CopyTextureRegion {
            destination: md::TextureCopyLocation::Resource {
                resource: id(3),
                subresource: 2,
            },
            destination_x: 1,
            destination_y: 2,
            destination_z: 3,
            source: md::TextureCopyLocation::PlacedFootprint {
                resource: id(2),
                offset: 512,
                footprint: md::SubresourceFootprint {
                    format: 28,
                    width: 8,
                    height: 4,
                    depth: 1,
                    row_pitch: 256,
                },
            },
            source_box: Some(md::Box3D {
                left: 0,
                top: 0,
                front: 0,
                right: 8,
                bottom: 4,
                back: 1,
            }),
        },
        Command::CopyResource {
            destination: id(3),
            source: id(4),
        },
        Command::SetPipelineState {
            pipeline: Some(id(5)),
        },
        Command::SetDescriptorHeaps {
            heaps: vec![id(20), id(21)],
        },
        Command::SetGraphicsRootSignature {
            root_signature: Some(id(8)),
        },
        Command::SetComputeRootSignature {
            root_signature: None,
        },
        Command::SetGraphicsRootDescriptorTable {
            root_parameter: 0,
            base: descriptor,
        },
        Command::SetComputeRootDescriptorTable {
            root_parameter: 1,
            base: descriptor,
        },
        Command::SetGraphicsRoot32BitConstant {
            root_parameter: 2,
            value: 42,
            offset: 0,
        },
        Command::SetComputeRoot32BitConstant {
            root_parameter: 2,
            value: 43,
            offset: 1,
        },
        Command::SetGraphicsRoot32BitConstants {
            root_parameter: 2,
            values: vec![1, 2, 3],
            offset: 0,
        },
        Command::SetComputeRoot32BitConstants {
            root_parameter: 2,
            values: vec![4, 5],
            offset: 2,
        },
        Command::SetGraphicsRootBufferView {
            root_parameter: 3,
            kind: md::RootBufferViewKind::ConstantBuffer,
            resource: id(1),
            offset: 256,
        },
        Command::SetComputeRootBufferView {
            root_parameter: 4,
            kind: md::RootBufferViewKind::UnorderedAccess,
            resource: id(2),
            offset: 512,
        },
        Command::IASetPrimitiveTopology { topology: 5 },
        Command::IASetVertexBuffers {
            start_slot: 0,
            views: vec![md::VertexBufferView {
                resource: id(1),
                offset: 0,
                size: 96,
                stride: 12,
            }],
        },
        Command::IASetIndexBuffer {
            view: md::IndexBufferView {
                resource: id(2),
                offset: 0,
                size: 64,
                format: 43,
            },
        },
        Command::RSSetViewports {
            viewports: vec![md::Viewport {
                top_left_x: 0.0,
                top_left_y: 0.0,
                width: 64.0,
                height: 64.0,
                min_depth: 0.0,
                max_depth: 1.0,
            }],
        },
        Command::RSSetScissorRects {
            rects: vec![md::Rect {
                left: 0,
                top: 0,
                right: 64,
                bottom: 64,
            }],
        },
        Command::OMSetBlendFactor {
            factor: [1.0, 0.5, 0.25, 1.0],
        },
        Command::OMSetStencilRef { value: 7 },
        Command::OMSetRenderTargets {
            render_targets: vec![descriptor],
            depth_stencil: Some(md::DescriptorRef {
                heap: id(21),
                index: 0,
            }),
        },
        Command::ClearDepthStencilView {
            view: descriptor,
            flags: 3,
            depth: 1.0,
            stencil: 0,
            rects: vec![md::Rect {
                left: 0,
                top: 0,
                right: 32,
                bottom: 32,
            }],
        },
        Command::ClearRenderTargetView {
            view: descriptor,
            color: [0.1, 0.2, 0.3, 1.0],
            rects: vec![],
        },
        Command::ClearUnorderedAccessViewUint {
            gpu_view: descriptor,
            cpu_view: descriptor,
            resource: id(2),
            values: [1, 2, 3, 4],
            rects: vec![],
        },
        Command::ClearUnorderedAccessViewFloat {
            gpu_view: descriptor,
            cpu_view: descriptor,
            resource: id(2),
            values: [1.0, 2.0, 3.0, 4.0],
            rects: vec![],
        },
        Command::DrawInstanced {
            vertex_count_per_instance: 3,
            instance_count: 1,
            start_vertex_location: 0,
            start_instance_location: 0,
        },
        Command::DrawIndexedInstanced {
            index_count_per_instance: 6,
            instance_count: 2,
            start_index_location: 0,
            base_vertex_location: -1,
            start_instance_location: 0,
        },
        Command::Dispatch { x: 4, y: 2, z: 1 },
        Command::ResolveSubresource {
            destination: id(3),
            destination_subresource: 0,
            source: id(4),
            source_subresource: 0,
            format: 28,
        },
        Command::ExecuteIndirect {
            command_signature: id(30),
            max_command_count: 3,
            argument_buffer: id(1),
            argument_buffer_offset: 64,
            count_buffer: Some(id(2)),
            count_buffer_offset: 128,
        },
        Command::SOSetTargets {
            start_slot: 0,
            targets: vec![md::StreamOutputTarget {
                buffer: id(1),
                offset: 16,
                size: 128,
                filled_size_buffer: id(2),
                filled_size_offset: 8,
            }],
        },
        Command::BeginQuery {
            heap: id(31),
            query_type: 2,
            index: 0,
        },
        Command::EndQuery {
            heap: id(31),
            query_type: 2,
            index: 0,
        },
        Command::ResolveQueryData {
            heap: id(31),
            query_type: 2,
            start_index: 0,
            query_count: 1,
            destination: id(1),
            destination_offset: 256,
        },
        Command::SetPredication {
            buffer: Some(id(1)),
            offset: 32,
            operation: 0,
        },
        Command::Marker(md::Marker {
            kind: md::MarkerKind::Begin,
            metadata: 1,
            data: vec![65, 66, 67],
        }),
        Command::CopyTiles {
            resource: id(3),
            start: md::TileCoordinate {
                x: 1,
                y: 2,
                z: 3,
                subresource: 4,
            },
            region_size: md::TileRegionSize {
                num_tiles: 6,
                use_box: true,
                width: 3,
                height: 2,
                depth: 1,
            },
            buffer: id(2),
            buffer_offset: 512,
            flags: 1,
        },
        Command::ClearState {
            pipeline: Some(id(5)),
        },
        Command::EnhancedBarriers {
            barriers: vec![
                md::EnhancedBarrier::Global {
                    sync_before: 1,
                    sync_after: 2,
                    access_before: 0,
                    access_after: 1024,
                },
                md::EnhancedBarrier::Texture {
                    resource: id(3),
                    range: md::BarrierSubresourceRange {
                        index_or_first_mip: 0,
                        num_mip_levels: 1,
                        first_array_slice: 0,
                        num_array_slices: 1,
                        first_plane: 0,
                        num_planes: 1,
                    },
                    sync_before: 2,
                    sync_after: 4,
                    access_before: 8,
                    access_after: 64,
                    layout_before: 2,
                    layout_after: 6,
                    flags: 0,
                },
                md::EnhancedBarrier::Buffer {
                    resource: id(1),
                    offset: 0,
                    size: 64,
                    sync_before: 4,
                    sync_after: 8,
                    access_before: 16,
                    access_after: 2048,
                },
            ],
        },
        Command::OMSetDepthBounds {
            min_depth: 0.25,
            max_depth: 0.75,
        },
        Command::SetSamplePositions {
            samples_per_pixel: 4,
            pixels: 2,
            positions: vec![
                md::SamplePosition { x: -2, y: -2 },
                md::SamplePosition { x: 2, y: 2 },
            ],
        },
        Command::ResolveSubresourceRegion {
            destination: id(3),
            destination_subresource: 1,
            destination_x: 2,
            destination_y: 3,
            source: id(1),
            source_subresource: 0,
            source_rect: Some(md::Rect {
                left: 0,
                top: 0,
                right: 4,
                bottom: 4,
            }),
            format: 28,
            resolve_mode: 1,
        },
        Command::SetViewInstanceMask { mask: 0xff },
        Command::RSSetShadingRate {
            base: 2,
            combiners: Some([1, 2]),
        },
        Command::RSSetShadingRateImage {
            resource: Some(id(3)),
        },
        Command::DispatchMesh { x: 2, y: 3, z: 4 },
        Command::WriteBufferImmediate {
            values: vec![md::BufferImmediateWrite {
                resource: id(1),
                offset: 8,
                value: 0x1234,
            }],
            modes: vec![1],
        },
        Command::OMSetFrontAndBackStencilRef { front: 1, back: 2 },
        Command::RSSetDepthBias {
            depth_bias: 1.0,
            depth_bias_clamp: 2.0,
            slope_scaled_depth_bias: 3.0,
        },
        Command::IASetIndexBufferStripCutValue { value: 1 },
    ]
}

#[test]
fn direct3d_content_records_round_trip() {
    round_trip(md::Record::ContentBlocks {
        frame: 3,
        stage: ContentStage::Start,
        resource: id(4),
        data_len: (64 << 10) + 1,
        keys: vec![[1; 16], [2; 16]],
    });
    round_trip(md::Record::ContentReuse(lampas_model::ContentReuse {
        frame: 3,
        stage: ContentStage::End,
        resource: id(4),
        source: lampas_model::ContentSource::new(3, ContentStage::Start),
    }));
    round_trip(md::Record::ContentPart {
        frame: 3,
        stage: ContentStage::End,
        resource: id(4),
        offset: 16,
        total: 64,
        data: vec![9; 16],
    });
    round_trip(md::Record::ContentPartBlocks {
        frame: 3,
        stage: ContentStage::End,
        resource: id(4),
        offset: 16,
        total: 130,
        data_len: (64 << 10) + 1,
        keys: vec![[1; 16], [2; 16]],
    });
    round_trip(md::Record::ContentPartReuse(
        lampas_model::ContentPartReuse {
            frame: 3,
            stage: ContentStage::End,
            resource: id(4),
            offset: 0,
            len: 16,
            total: 64,
            source: lampas_model::ContentSource::new(3, ContentStage::Start),
        },
    ));
    round_trip(md::Record::ContentStats {
        frame: 3,
        stats: lampas_model::ContentCaptureStats {
            captured: 4,
            captured_bytes: 1024,
            skipped: 2,
            skipped_bytes: 512,
            reused: 3,
            reused_bytes: 768,
        },
    });
}

#[test]
fn direct3d_records_round_trip() {
    round_trip(md::Record::CaptureInfo(md::CaptureInfo {
        tool_version: "0.1.0".to_owned(),
        feature_level: 0xc000,
        executable: "probe.exe".to_owned(),
        started_unix_seconds: 7,
        process_id: 42,
    }));
    round_trip(md::Record::CaptureEnvironment(CaptureEnvironment {
        os: OperatingSystem::Windows,
        architecture: Architecture::X86_64,
        machine: Some("workstation".to_owned()),
        device: None,
    }));
    round_trip(md::Record::Device(md::DeviceInfo {
        name: "adapter".to_owned(),
        adapter_luid: 0x1234_5678_9abc_def0,
    }));
    for heap in [
        md::HeapType::Default,
        md::HeapType::Upload,
        md::HeapType::Readback,
        md::HeapType::GpuUpload,
        md::HeapType::Custom {
            cpu_page_property: 1,
            memory_pool: 2,
        },
    ] {
        round_trip(md::Record::Resource {
            id: id(3),
            resource: buffer_resource("buffer", 4096, heap, 0),
            created: 1,
        });
    }
    round_trip(md::Record::Resource {
        id: id(4),
        resource: texture_resource(),
        created: 2,
    });
    round_trip(md::Record::RootSignature {
        id: id(8),
        root_signature: md::RootSignature {
            node_mask: 0,
            blob: vec![1, 2, 3, 4],
            library: None,
        },
    });
    round_trip(md::Record::Pipeline {
        id: id(5),
        pipeline: graphics_pipeline(),
    });
    round_trip(md::Record::Pipeline {
        id: id(6),
        pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
            root_signature: None,
            cs: vec![9, 8, 7],
            node_mask: 0,
            cached_pso: vec![],
            flags: 0,
        })),
    });
    round_trip(md::Record::DescriptorHeap {
        id: id(20),
        heap: md::DescriptorHeapDesc {
            heap_type: 0,
            num_descriptors: 16,
            flags: 1,
            node_mask: 0,
            gpu_start: 0,
            increment: 0,
        },
    });
    let descriptors = [
        md::Descriptor::ConstantBufferView {
            buffer: Some(id(1)),
            offset: 256,
            size: 64,
        },
        md::Descriptor::ShaderResourceView {
            resource: Some(id(2)),
            desc: Some(md::SrvDesc {
                format: 28,
                component_mapping: 0x1688,
                dimension: md::SrvDimension::Texture2D {
                    most_detailed_mip: 0,
                    mip_levels: 1,
                    plane_slice: 0,
                    resource_min_lod_clamp: 0.0,
                },
            }),
        },
        md::Descriptor::UnorderedAccessView {
            resource: Some(id(2)),
            counter_resource: None,
            desc: Some(md::UavDesc {
                format: 42,
                dimension: md::UavDimension::Buffer {
                    first_element: 0,
                    num_elements: 4,
                    structure_byte_stride: 4,
                    counter_offset: 0,
                    flags: 0,
                },
            }),
        },
        md::Descriptor::RenderTargetView {
            resource: Some(id(3)),
            desc: Some(md::RtvDesc {
                format: 28,
                dimension: md::RtvDimension::Texture2DArray {
                    mip_slice: 0,
                    first_array_slice: 0,
                    array_size: 1,
                    plane_slice: 0,
                },
            }),
        },
        md::Descriptor::DepthStencilView {
            resource: Some(id(3)),
            desc: Some(md::DsvDesc {
                format: 40,
                flags: 0,
                dimension: md::DsvDimension::Texture2D { mip_slice: 0 },
            }),
        },
        md::Descriptor::Sampler(md::SamplerDesc {
            filter: 0x55,
            address_u: 1,
            address_v: 1,
            address_w: 1,
            mip_lod_bias: 0.0,
            max_anisotropy: 1,
            comparison_func: 8,
            border_color: md::SamplerBorderColor::Float([0.0, 0.0, 0.0, 0.0]),
            min_lod: 0.0,
            max_lod: 1.0,
            flags: 0,
        }),
    ];
    for descriptor in descriptors {
        round_trip(md::Record::Descriptor {
            frame: 1,
            heap: id(20),
            index: 0,
            descriptor,
        });
    }
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::Execute {
            queue: id(20),
            commands: all_commands(),
        },
    });
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::Signal {
            queue: id(20),
            fence: id(21),
            value: 7,
        },
    });
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::Wait {
            queue: id(20),
            fence: id(21),
            value: 6,
        },
    });
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::Marker {
            queue: id(20),
            marker: md::Marker {
                kind: md::MarkerKind::Set,
                metadata: 2,
                data: vec![1, 2],
            },
        },
    });
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::UpdateTileMappings {
            queue: id(20),
            update: md::TileMappingUpdate {
                resource: id(3),
                regions: vec![md::TileRegion {
                    start: md::TileCoordinate {
                        x: 0,
                        y: 0,
                        z: 0,
                        subresource: 0,
                    },
                    size: md::TileRegionSize {
                        num_tiles: 4,
                        use_box: false,
                        width: 0,
                        height: 0,
                        depth: 0,
                    },
                }],
                heap: Some(id(22)),
                ranges: vec![md::TileRange {
                    flags: 0,
                    heap_start_offset: 0,
                    tile_count: 4,
                }],
                flags: 0,
                whole_resource: false,
            },
        },
    });
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::CopyTileMappings {
            queue: id(20),
            copy: md::TileMappingCopy {
                destination: id(3),
                destination_coordinate: md::TileCoordinate {
                    x: 0,
                    y: 0,
                    z: 0,
                    subresource: 0,
                },
                source: id(4),
                source_coordinate: md::TileCoordinate {
                    x: 0,
                    y: 0,
                    z: 0,
                    subresource: 0,
                },
                region_size: md::TileRegionSize {
                    num_tiles: 4,
                    use_box: false,
                    width: 0,
                    height: 0,
                    depth: 0,
                },
                flags: 0,
            },
        },
    });
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::HostWrite {
            resource: id(3),
            offset: 8,
            data: vec![1, 2, 3],
        },
    });
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::HostTextureWrite {
            resource: id(3),
            subresource: 2,
            destination_box: Some(md::Box3D {
                left: 1,
                top: 2,
                front: 0,
                right: 3,
                bottom: 4,
                back: 1,
            }),
            row_pitch: 16,
            depth_pitch: 32,
            data: vec![4, 5, 6, 7],
        },
    });
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::HostTextureWrite {
            resource: id(4),
            subresource: 0,
            destination_box: None,
            row_pitch: 8,
            depth_pitch: 8,
            data: vec![8, 9],
        },
    });
    round_trip(md::Record::Queue {
        id: id(20),
        queue: md::QueueDesc {
            queue_type: 0,
            priority: 0,
            flags: 0,
            node_mask: 0,
        },
        timestamp_frequency: 10_000_000,
    });
    round_trip(md::Record::Fence {
        id: id(21),
        fence: md::FenceDesc {
            initial_value: 3,
            flags: 0,
        },
    });
    round_trip(md::Record::Heap {
        id: id(22),
        heap: md::HeapDesc {
            size: 65536,
            heap_type: 1,
            cpu_page_property: 0,
            memory_pool: 0,
            creation_node_mask: 1,
            visible_node_mask: 1,
            alignment: 65536,
            flags: 0,
        },
    });
    round_trip(md::Record::QueryHeap {
        id: id(31),
        heap: md::QueryHeapDesc {
            query_type: 1,
            count: 4,
            node_mask: 0,
            flags: 0,
        },
    });
    round_trip(md::Record::CommandSignature {
        id: id(30),
        signature: md::CommandSignature {
            root_signature: Some(id(8)),
            byte_stride: 32,
            node_mask: 0,
            arguments: vec![
                md::IndirectArgument::DrawIndexed,
                md::IndirectArgument::Constant {
                    root_parameter: 1,
                    destination_offset: 0,
                    count: 4,
                },
                md::IndirectArgument::VertexBuffer { slot: 2 },
                md::IndirectArgument::IndexBuffer,
                md::IndirectArgument::ConstantBufferView { root_parameter: 3 },
                md::IndirectArgument::ShaderResourceView { root_parameter: 4 },
                md::IndirectArgument::UnorderedAccessView { root_parameter: 5 },
                md::IndirectArgument::DispatchRays,
                md::IndirectArgument::DispatchMesh,
                md::IndirectArgument::IncrementingConstant {
                    root_parameter: 6,
                    destination_offset: 2,
                },
                md::IndirectArgument::Draw,
                md::IndirectArgument::Dispatch,
            ],
        },
    });
    round_trip(md::Record::Swapchain {
        id: id(32),
        swapchain: md::SwapchainDesc {
            width: 1280,
            height: 720,
            format: 28,
            stereo: false,
            sample_count: 1,
            sample_quality: 0,
            buffer_usage: 0,
            buffer_count: 2,
            scaling: 0,
            swap_effect: 4,
            alpha_mode: 0,
            flags: 0,
        },
    });
    round_trip(md::Record::Present {
        frame: 1,
        present: md::Present {
            swapchain: id(32),
            image_index: 0,
            image: id(3),
            sync_interval: 1,
            flags: 0,
        },
    });
    round_trip(md::Record::QueryResult {
        frame: 1,
        result: md::QueryResult {
            heap: id(31),
            query_type: 2,
            index: 1,
            event: 4,
            counters: 1,
            values: vec![100],
        },
    });
    round_trip(md::Record::FenceValue {
        frame: 1,
        fence: id(21),
        value: 5,
    });
    round_trip(md::Record::TileMapping {
        frame: 0,
        operation: md::TileMappingOperation::Copy(md::TileMappingCopy {
            destination: id(3),
            destination_coordinate: md::TileCoordinate {
                x: 0,
                y: 0,
                z: 0,
                subresource: 0,
            },
            source: id(4),
            source_coordinate: md::TileCoordinate {
                x: 0,
                y: 0,
                z: 0,
                subresource: 0,
            },
            region_size: md::TileRegionSize {
                num_tiles: 1,
                use_box: false,
                width: 0,
                height: 0,
                depth: 0,
            },
            flags: 0,
        }),
    });
    round_trip(md::Record::ResourceState {
        frame: 1,
        resource: id(3),
        states: vec![8, 8],
    });
    round_trip(md::Record::ResourceLayout {
        frame: 1,
        resource: id(3),
        layouts: vec![Some(2), None],
    });
    round_trip(md::Record::FrameBegin(1));
    round_trip(md::Record::FrameEnd(1));
    round_trip(md::Record::Content {
        frame: 1,
        stage: ContentStage::Start,
        resource: id(3),
        data: vec![1, 2, 3, 4],
    });
    round_trip(md::Record::ProtectedSession {
        id: id(30),
        session: md::ProtectedSessionDesc {
            node_mask: 1,
            flags: 0,
            protection_type: Some(0x1234_5678_9abc_def0_0123_4567_89ab_cdef),
        },
    });
    round_trip(md::Record::ProtectedSession {
        id: id(31),
        session: md::ProtectedSessionDesc {
            node_mask: 0,
            flags: 1,
            protection_type: None,
        },
    });
    round_trip(md::Record::ProtectedObject {
        object: id(3),
        session: id(30),
    });
    round_trip(md::Record::Blocker("blocked".to_owned()));
    round_trip(md::Record::Warning("warning".to_owned()));
    round_trip(md::Record::DebugFile(md::DebugFile {
        path: "shaders/debug.pdb".to_owned(),
        data: vec![1, 2, 3, 4],
    }));
}

#[test]
fn direct3d_guid_texture_layout_round_trips_with_its_guid() {
    let guid = [
        0xc7, 0x3c, 0x1b, 0x45, 0xce, 0x91, 0xfa, 0x49, 0xba, 0x67, 0x0d, 0xca, 0x71, 0x9c, 0xcb,
        0xb8,
    ];
    let mut desc = texture_resource();
    let md::ResourceKind::Texture(texture) = &mut desc.kind else {
        unreachable!();
    };
    texture.layout = md::TEXTURE_LAYOUT_GUID;
    texture.layout_guid = Some(guid);
    assert_eq!(texture.guid_layout(), Some(guid));
    let record = md::Record::Resource {
        id: id(4),
        resource: desc,
        created: 2,
    };
    let encoded = record.encode().unwrap();
    let decoded = md::Record::decode(record.chunk_id(), &encoded).unwrap();
    assert_eq!(decoded, record);
    let md::Record::Resource { resource, .. } = decoded else {
        unreachable!();
    };
    let md::ResourceKind::Texture(texture) = &resource.kind else {
        unreachable!();
    };
    assert_eq!(texture.guid_layout(), Some(guid));
}

#[test]
fn direct3d_sampler_feedback_mip_region_round_trips() {
    let mut desc = texture_resource();
    let md::ResourceKind::Texture(texture) = &mut desc.kind else {
        unreachable!();
    };
    texture.sampler_feedback_mip_region = [4, 8, 1];
    assert_eq!(texture.mip_region(), Some([4, 8, 1]));
    let record = md::Record::Resource {
        id: id(4),
        resource: desc,
        created: 2,
    };
    let encoded = record.encode().unwrap();
    let decoded = md::Record::decode(record.chunk_id(), &encoded).unwrap();
    assert_eq!(decoded, record);
    let md::Record::Resource { resource, .. } = decoded else {
        unreachable!();
    };
    let md::ResourceKind::Texture(texture) = &resource.kind else {
        unreachable!();
    };
    assert_eq!(texture.mip_region(), Some([4, 8, 1]));
}

#[test]
fn direct3d_planar_texture_subresource_count_includes_planes() {
    let desc = md::ResourceDesc {
        name: "nv12".to_owned(),
        heap: md::HeapType::Default,
        heap_flags: 0,
        alignment: 0,
        flags: 0,
        initial_state: 0,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: None,
        kind: md::ResourceKind::Texture(md::TextureDesc {
            dimension: md::TextureDimension::Texture2D,
            width: 16,
            height: 16,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: 103,
            sample_count: 1,
            sample_quality: 0,
            layout: 0,
            layout_guid: None,
            sampler_feedback_mip_region: [0, 0, 0],
        }),
        placement: md::ResourcePlacement::Committed,
    };
    assert_eq!(desc.plane_count(), 2);
    assert_eq!(desc.subresource_count(), 2);
}

#[test]
fn direct3d_depth_stencil_and_multisample_subresource_counts_include_planes() {
    let texture = |format, sample_count, depth_or_array_size, mip_levels, flags| md::ResourceDesc {
        name: String::new(),
        heap: md::HeapType::Default,
        heap_flags: 0,
        alignment: 0,
        flags,
        initial_state: 0,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: None,
        kind: md::ResourceKind::Texture(md::TextureDesc {
            dimension: md::TextureDimension::Texture2D,
            width: 8,
            height: 8,
            depth_or_array_size,
            mip_levels,
            format,
            sample_count,
            sample_quality: 0,
            layout: 0,
            layout_guid: None,
            sampler_feedback_mip_region: [0, 0, 0],
        }),
        placement: md::ResourcePlacement::Committed,
    };
    let single = texture(45, 1, 2, 1, md::RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
    assert_eq!(single.plane_count(), 2);
    assert_eq!(single.subresource_count(), 4);
    let multisampled = texture(45, 4, 2, 1, md::RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
    assert_eq!(multisampled.sample_count(), 4);
    assert_eq!(multisampled.plane_count(), 2);
    assert_eq!(multisampled.subresource_count(), 4);
    let typeless_float = texture(53, 1, 1, 1, 0);
    assert_eq!(
        typeless_float.pixel_format(),
        Some(lampas_image::PixelFormat::R16Sfloat)
    );
    let typeless_depth = texture(53, 4, 1, 1, md::RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
    assert_eq!(
        typeless_depth.pixel_format(),
        Some(lampas_image::PixelFormat::D16Unorm)
    );
    assert_eq!(typeless_depth.subresource_count(), 1);
}

#[test]
fn direct3d_records_reject_unknown_chunk_and_discriminant_tags() {
    let mut content = Vec::new();
    content.extend_from_slice(&1u32.to_le_bytes());
    content.push(9);
    content.extend_from_slice(&3u32.to_le_bytes());
    content.extend_from_slice(&0u32.to_le_bytes());
    assert!(matches!(
        md::Record::decode(lampas_format::ids::D3D_CONTENT, &content),
        Err(Error::UnknownTag {
            kind: "content stage",
            value: 9
        })
    ));

    let resource = md::Record::Resource {
        id: id(1),
        resource: buffer_resource("", 16, md::HeapType::Upload, 0),
        created: 1,
    };
    let mut encoded = resource.encode().unwrap();
    encoded[8] = 9;
    assert!(matches!(
        md::Record::decode(lampas_format::ids::D3D_RESOURCE, &encoded),
        Err(Error::UnknownTag {
            kind: "direct3d buffer heap",
            value: 9
        })
    ));

    let mut writer = Writer::new();
    writer.u32(1);
    writer.u8(0);
    writer.u32(0);
    writer.count(1).unwrap();
    writer.u8(200);
    let bytes = writer.finish();
    let decoded = md::Record::decode(lampas_format::ids::D3D_SUBMISSION, &bytes);
    assert!(
        matches!(
            decoded,
            Err(Error::UnknownTag {
                kind: "direct3d command",
                value: 200
            })
        ),
        "unexpected submission decode: {decoded:?}"
    );
    let mut writer = Writer::new();
    writer.u32(1);
    writer.u8(10);
    let bytes = writer.finish();
    assert!(matches!(
        md::Record::decode(lampas_format::ids::D3D_SUBMISSION, &bytes),
        Err(Error::UnknownTag {
            kind: "direct3d submission",
            value: 10
        })
    ));
    assert!(matches!(
        md::Record::decode(lampas_format::ids::D3D_WARNING, &[1, 0, 0]),
        Err(Error::Binary(_))
    ));
    assert!(matches!(
        md::Record::decode(lampas_format::ids::CAPTURE_INFO, &[]),
        Err(Error::UnknownChunk(_))
    ));
}

#[test]
fn direct3d_stream_pipeline_graphics_variants_match_graphics_pipeline() {
    let graphics = md::PipelineDesc::Graphics(Box::new(md::GraphicsPipeline {
        root_signature: Some(id(8)),
        vs: vec![1],
        ps: vec![2],
        ds: Vec::new(),
        hs: Vec::new(),
        gs: Vec::new(),
        stream_output: md::StreamOutput {
            entries: Vec::new(),
            buffer_strides: Vec::new(),
            rasterized_stream: 0,
        },
        blend_state: md::BlendDesc {
            alpha_to_coverage_enable: false,
            independent_blend_enable: false,
            render_targets: [md::RenderTargetBlend {
                blend_enable: true,
                logic_op_enable: false,
                src_blend: 1,
                dest_blend: 2,
                blend_op: 1,
                src_blend_alpha: 1,
                dest_blend_alpha: 2,
                blend_op_alpha: 1,
                logic_op: 0,
                render_target_write_mask: 0,
            }; 8],
        },
        sample_mask: u32::MAX,
        rasterizer_state: md::RasterizerDesc {
            fill_mode: 3,
            cull_mode: 2,
            front_counter_clockwise: false,
            depth_bias: 0,
            depth_bias_clamp: 0.0,
            slope_scaled_depth_bias: 0.0,
            depth_clip_enable: true,
            multisample_enable: false,
            antialiased_line_enable: false,
            forced_sample_count: 0,
            conservative_raster: 0,
        },
        depth_stencil_state: md::DepthStencilDesc {
            depth_enable: true,
            depth_write_mask: 1,
            depth_func: 2,
            stencil_enable: true,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            front_face: md::DepthStencilOp {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 1,
                stencil_pass_op: 3,
                stencil_func: 2,
            },
            back_face: md::DepthStencilOp {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 1,
                stencil_pass_op: 3,
                stencil_func: 2,
            },
        },
        input_layout: Vec::new(),
        ib_strip_cut_value: 0,
        primitive_topology_type: 4,
        num_render_targets: 1,
        rtv_formats: [28, 0, 0, 0, 0, 0, 0, 0],
        dsv_format: 0,
        sample_count: 1,
        sample_quality: 0,
        node_mask: 0,
        cached_pso: vec![9],
        flags: 0,
    }));
    let view = graphics.graphics().unwrap();
    let rasterizer_state = view.rasterizer_state;
    let depth_stencil_state = view.depth_stencil_state;
    let blend_state = view.blend_state.clone();
    let stream = md::PipelineDesc::Stream(Box::new(md::StreamPipeline {
        subobjects: vec![
            md::PipelineSubobject::RootSignature {
                root_signature: Some(id(8)),
            },
            md::PipelineSubobject::VertexShader(vec![1]),
            md::PipelineSubobject::PixelShader(vec![2]),
            md::PipelineSubobject::Blend(Box::new(blend_state)),
            md::PipelineSubobject::Rasterizer(rasterizer_state),
            md::PipelineSubobject::DepthStencil(depth_stencil_state),
            md::PipelineSubobject::CachedPso(vec![9]),
        ],
    }));
    for variant in [
        md::GraphicsPipelineVariant::DepthTestDisabled,
        md::GraphicsPipelineVariant::StencilTestDisabled,
        md::GraphicsPipelineVariant::CullingDisabled,
        md::GraphicsPipelineVariant::WriteMaskDisabled { slot: 0 },
        md::GraphicsPipelineVariant::BlendDisabled { slot: 0 },
    ] {
        let left_pipeline = graphics.with_graphics_variant(variant).unwrap();
        let right_pipeline = stream.with_graphics_variant(variant).unwrap();
        let left = left_pipeline.graphics().unwrap();
        let right = right_pipeline.graphics().unwrap();
        assert_eq!(left.depth_stencil_state, right.depth_stencil_state);
        assert_eq!(left.rasterizer_state, right.rasterizer_state);
        assert_eq!(left.blend_state, right.blend_state);
    }
    let edited = stream
        .with_graphics_variant(md::GraphicsPipelineVariant::CullingDisabled)
        .unwrap();
    let md::PipelineDesc::Stream(stream) = edited else {
        panic!("expected pipeline state stream");
    };
    assert!(
        !stream
            .subobjects
            .iter()
            .any(|subobject| matches!(subobject, md::PipelineSubobject::CachedPso(_)))
    );
}

#[test]
fn direct3d_state_object_graphics_variant_edits_or_injects_state_subobjects() {
    let desc = md::StateObjectDesc {
        object_type: 4,
        roots: Vec::new(),
        subobjects: vec![
            md::StateSubobject::Graphics(Box::new(md::PipelineSubobject::DepthStencil1(
                md::DepthStencilDesc1 {
                    depth_enable: true,
                    depth_write_mask: 1,
                    depth_func: 2,
                    stencil_enable: true,
                    stencil_read_mask: 0xff,
                    stencil_write_mask: 0xff,
                    front_face: md::DepthStencilOp {
                        stencil_fail_op: 1,
                        stencil_depth_fail_op: 1,
                        stencil_pass_op: 1,
                        stencil_func: 8,
                    },
                    back_face: md::DepthStencilOp {
                        stencil_fail_op: 1,
                        stencil_depth_fail_op: 1,
                        stencil_pass_op: 1,
                        stencil_func: 8,
                    },
                    depth_bounds_test_enable: false,
                },
            ))),
            md::StateSubobject::Graphics(Box::new(md::PipelineSubobject::Rasterizer2(
                md::RasterizerDesc2 {
                    fill_mode: 3,
                    cull_mode: 3,
                    front_counter_clockwise: false,
                    depth_bias: 0.0,
                    depth_bias_clamp: 0.0,
                    slope_scaled_depth_bias: 0.0,
                    depth_clip_enable: true,
                    line_rasterization_mode: 0,
                    forced_sample_count: 0,
                    conservative_raster: 0,
                },
            ))),
            md::StateSubobject::GenericProgram {
                program_name: "Main".to_owned(),
                exports: Vec::new(),
                subobjects: vec![0, 1],
            },
        ],
    };
    let depth = desc
        .with_graphics_variant(md::GraphicsPipelineVariant::DepthTestDisabled)
        .expect("depth variant");
    let md::StateSubobject::Graphics(graphics) = &depth.subobjects[0] else {
        panic!("expected edited depth subobject");
    };
    let md::PipelineSubobject::DepthStencil1(state) = graphics.as_ref() else {
        panic!("expected depth stencil 1");
    };
    assert!(!state.depth_enable);
    assert!(state.stencil_enable);
    let stencil = desc
        .with_graphics_variant(md::GraphicsPipelineVariant::StencilTestDisabled)
        .expect("stencil variant");
    let md::StateSubobject::Graphics(graphics) = &stencil.subobjects[0] else {
        panic!("expected edited depth subobject");
    };
    let md::PipelineSubobject::DepthStencil1(state) = graphics.as_ref() else {
        panic!("expected depth stencil 1");
    };
    assert!(state.depth_enable);
    assert!(!state.stencil_enable);
    let culled = desc
        .with_graphics_variant(md::GraphicsPipelineVariant::CullingDisabled)
        .expect("culling variant");
    let md::StateSubobject::Graphics(graphics) = &culled.subobjects[1] else {
        panic!("expected edited rasterizer subobject");
    };
    let md::PipelineSubobject::Rasterizer2(rasterizer) = graphics.as_ref() else {
        panic!("expected rasterizer 2");
    };
    assert_eq!(rasterizer.cull_mode, 1);

    let bare = md::StateObjectDesc {
        object_type: 4,
        roots: Vec::new(),
        subobjects: vec![md::StateSubobject::GenericProgram {
            program_name: "Main".to_owned(),
            exports: Vec::new(),
            subobjects: Vec::new(),
        }],
    };
    let inserted = bare
        .with_graphics_variant(md::GraphicsPipelineVariant::CullingDisabled)
        .expect("inserted rasterizer");
    assert_eq!(inserted.subobjects.len(), 2);
    let md::StateSubobject::Graphics(graphics) = &inserted.subobjects[1] else {
        panic!("expected inserted rasterizer subobject");
    };
    let md::PipelineSubobject::Rasterizer(rasterizer) = graphics.as_ref() else {
        panic!("expected inserted rasterizer");
    };
    assert_eq!(rasterizer.cull_mode, 1);
    let md::StateSubobject::GenericProgram { subobjects, .. } = &inserted.subobjects[0] else {
        panic!("expected generic program");
    };
    assert_eq!(subobjects, &vec![1]);
    let inserted_blend = bare
        .with_graphics_variant(md::GraphicsPipelineVariant::WriteMaskDisabled { slot: 2 })
        .expect("inserted blend");
    let md::StateSubobject::Graphics(graphics) = &inserted_blend.subobjects[1] else {
        panic!("expected inserted blend subobject");
    };
    let md::PipelineSubobject::Blend(blend) = graphics.as_ref() else {
        panic!("expected inserted blend");
    };
    assert_eq!(blend.render_targets[2].render_target_write_mask, 0xf);
    assert!(
        bare.with_graphics_variant(md::GraphicsPipelineVariant::WriteMaskDisabled { slot: 8 })
            .is_none()
    );
    let no_program = md::StateObjectDesc {
        object_type: 4,
        roots: Vec::new(),
        subobjects: Vec::new(),
    };
    assert!(
        no_program
            .with_graphics_variant(md::GraphicsPipelineVariant::CullingDisabled)
            .is_none()
    );
}

#[test]
fn direct3d_stream_state_object_raytracing_and_workgraph_records_round_trip() {
    let address = md::BufferAddress {
        resource: id(1),
        offset: 16,
    };
    let stream = md::PipelineDesc::Stream(Box::new(md::StreamPipeline {
        subobjects: vec![
            md::PipelineSubobject::RootSignature {
                root_signature: Some(id(8)),
            },
            md::PipelineSubobject::VertexShader(vec![1, 2]),
            md::PipelineSubobject::PixelShader(vec![3]),
            md::PipelineSubobject::DomainShader(vec![4]),
            md::PipelineSubobject::HullShader(vec![5]),
            md::PipelineSubobject::GeometryShader(vec![6]),
            md::PipelineSubobject::ComputeShader(vec![7]),
            md::PipelineSubobject::AmplificationShader(vec![8]),
            md::PipelineSubobject::MeshShader(vec![9, 10]),
            md::PipelineSubobject::StreamOutput(md::StreamOutput {
                entries: vec![md::StreamOutputEntry {
                    stream: 0,
                    semantic_name: "SV_Position".to_owned(),
                    semantic_index: 0,
                    start_component: 0,
                    component_count: 4,
                    output_slot: 0,
                }],
                buffer_strides: vec![16],
                rasterized_stream: 0,
            }),
            md::PipelineSubobject::Blend(Box::new(md::BlendDesc {
                alpha_to_coverage_enable: false,
                independent_blend_enable: false,
                render_targets: [md::RenderTargetBlend {
                    blend_enable: false,
                    logic_op_enable: false,
                    src_blend: 1,
                    dest_blend: 2,
                    blend_op: 1,
                    src_blend_alpha: 1,
                    dest_blend_alpha: 2,
                    blend_op_alpha: 1,
                    logic_op: 0,
                    render_target_write_mask: 0xf,
                }; 8],
            })),
            md::PipelineSubobject::SampleMask(0xffff_ffff),
            md::PipelineSubobject::Rasterizer(md::RasterizerDesc {
                fill_mode: 3,
                cull_mode: 1,
                front_counter_clockwise: false,
                depth_bias: 0,
                depth_bias_clamp: 0.0,
                slope_scaled_depth_bias: 0.0,
                depth_clip_enable: true,
                multisample_enable: false,
                antialiased_line_enable: false,
                forced_sample_count: 0,
                conservative_raster: 0,
            }),
            md::PipelineSubobject::DepthStencil(md::DepthStencilDesc {
                depth_enable: true,
                depth_write_mask: 1,
                depth_func: 2,
                stencil_enable: false,
                stencil_read_mask: 0xff,
                stencil_write_mask: 0xff,
                front_face: md::DepthStencilOp {
                    stencil_fail_op: 1,
                    stencil_depth_fail_op: 1,
                    stencil_pass_op: 3,
                    stencil_func: 2,
                },
                back_face: md::DepthStencilOp {
                    stencil_fail_op: 1,
                    stencil_depth_fail_op: 1,
                    stencil_pass_op: 3,
                    stencil_func: 2,
                },
            }),
            md::PipelineSubobject::InputLayout(vec![md::InputElement {
                semantic_name: "POSITION".to_owned(),
                semantic_index: 0,
                format: 6,
                input_slot: 0,
                aligned_byte_offset: 0,
                input_slot_class: 0,
                instance_data_step_rate: 0,
            }]),
            md::PipelineSubobject::IbStripCutValue(0),
            md::PipelineSubobject::PrimitiveTopology(3),
            md::PipelineSubobject::RenderTargetFormats {
                num_render_targets: 1,
                formats: [28, 0, 0, 0, 0, 0, 0, 0],
            },
            md::PipelineSubobject::DepthStencilFormat(45),
            md::PipelineSubobject::SampleDesc {
                count: 1,
                quality: 0,
            },
            md::PipelineSubobject::NodeMask(1),
            md::PipelineSubobject::CachedPso(vec![11, 12]),
            md::PipelineSubobject::Flags(1),
            md::PipelineSubobject::DepthStencil1(md::DepthStencilDesc1 {
                depth_enable: true,
                depth_write_mask: 1,
                depth_func: 2,
                stencil_enable: false,
                stencil_read_mask: 0xff,
                stencil_write_mask: 0xff,
                front_face: md::DepthStencilOp {
                    stencil_fail_op: 1,
                    stencil_depth_fail_op: 1,
                    stencil_pass_op: 3,
                    stencil_func: 2,
                },
                back_face: md::DepthStencilOp {
                    stencil_fail_op: 1,
                    stencil_depth_fail_op: 1,
                    stencil_pass_op: 3,
                    stencil_func: 2,
                },
                depth_bounds_test_enable: true,
            }),
            md::PipelineSubobject::ViewInstancing {
                locations: vec![md::ViewInstanceLocation {
                    viewport_array_index: 0,
                    render_target_array_index: 1,
                }],
                flags: 1,
            },
            md::PipelineSubobject::DepthStencil2(md::DepthStencilDesc2 {
                depth_enable: true,
                depth_write_mask: 1,
                depth_func: 2,
                stencil_enable: true,
                front_face: md::DepthStencilOp1 {
                    stencil_fail_op: 1,
                    stencil_depth_fail_op: 1,
                    stencil_pass_op: 3,
                    stencil_func: 2,
                    stencil_read_mask: 0x0f,
                    stencil_write_mask: 0xf0,
                },
                back_face: md::DepthStencilOp1 {
                    stencil_fail_op: 1,
                    stencil_depth_fail_op: 1,
                    stencil_pass_op: 3,
                    stencil_func: 2,
                    stencil_read_mask: 0x0f,
                    stencil_write_mask: 0xf0,
                },
                depth_bounds_test_enable: true,
            }),
            md::PipelineSubobject::Rasterizer1(md::RasterizerDesc1 {
                fill_mode: 3,
                cull_mode: 1,
                front_counter_clockwise: false,
                depth_bias: 1.0,
                depth_bias_clamp: 2.0,
                slope_scaled_depth_bias: 3.0,
                depth_clip_enable: true,
                multisample_enable: false,
                antialiased_line_enable: false,
                forced_sample_count: 0,
                conservative_raster: 0,
            }),
            md::PipelineSubobject::Rasterizer2(md::RasterizerDesc2 {
                fill_mode: 3,
                cull_mode: 1,
                front_counter_clockwise: false,
                depth_bias: 1.0,
                depth_bias_clamp: 2.0,
                slope_scaled_depth_bias: 3.0,
                depth_clip_enable: true,
                line_rasterization_mode: 1,
                forced_sample_count: 0,
                conservative_raster: 0,
            }),
        ],
    }));
    round_trip(md::Record::Pipeline {
        id: id(9),
        pipeline: stream,
    });

    let subobjects = vec![
        md::StateSubobject::StateObjectConfig { flags: 0 },
        md::StateSubobject::GlobalRootSignature {
            root_signature: Some(id(8)),
        },
        md::StateSubobject::LocalRootSignature {
            root_signature: None,
        },
        md::StateSubobject::DxilLibrary {
            library: vec![1, 2, 3],
            exports: vec![md::ShaderExport {
                name: "RayGen".to_owned(),
                rename: Some("OldRayGen".to_owned()),
                flags: 0,
            }],
        },
        md::StateSubobject::ExistingCollection {
            collection: Some(id(7)),
            exports: vec![md::ShaderExport {
                name: "Miss".to_owned(),
                rename: None,
                flags: 2,
            }],
        },
        md::StateSubobject::SubobjectToExportsAssociation {
            subobject: 1,
            exports: vec!["RayGen".to_owned()],
        },
        md::StateSubobject::DxilSubobjectToExportsAssociation {
            subobject_name: "Subobject".to_owned(),
            exports: vec!["Miss".to_owned()],
        },
        md::StateSubobject::HitGroup {
            export_name: "HitGroup".to_owned(),
            kind: 0,
            any_hit: None,
            closest_hit: Some("ClosestHit".to_owned()),
            intersection: Some("Intersection".to_owned()),
        },
        md::StateSubobject::RaytracingShaderConfig {
            max_payload_size: 16,
            max_attribute_size: 8,
        },
        md::StateSubobject::RaytracingPipelineConfig {
            max_trace_recursion_depth: 2,
        },
        md::StateSubobject::RaytracingPipelineConfig1 {
            max_trace_recursion_depth: 3,
            flags: 1,
        },
        md::StateSubobject::NodeMask { node_mask: 1 },
        md::StateSubobject::Flags { flags: 0 },
        md::StateSubobject::GenericProgram {
            program_name: "Program".to_owned(),
            exports: vec!["Node".to_owned()],
            subobjects: vec![1, 2],
        },
        md::StateSubobject::WorkGraph {
            program_name: "Program".to_owned(),
            flags: 1,
            entrypoints: vec![md::NodeId {
                name: "Node".to_owned(),
                array_index: 0,
            }],
            nodes: vec![md::WorkGraphNode {
                node_type: 0,
                shader: "NodeShader".to_owned(),
                overrides_type: 1,
                overrides: md::NodeOverrides {
                    local_root_arguments_table_index: Some(2),
                    program_entry: Some(true),
                    new_name: Some(md::NodeId {
                        name: "Renamed".to_owned(),
                        array_index: 1,
                    }),
                    share_input_of: Some(md::NodeId {
                        name: "Other".to_owned(),
                        array_index: 2,
                    }),
                    dispatch_grid: Some([1, 2, 3]),
                    max_dispatch_grid: Some([4, 5, 6]),
                    output_overrides: vec![md::NodeOutputOverride {
                        output_index: 0,
                        new_name: Some(md::NodeId {
                            name: "Out".to_owned(),
                            array_index: 3,
                        }),
                        allow_sparse_nodes: Some(true),
                        max_records: Some(8),
                        max_records_shared_with_output_index: None,
                    }],
                },
            }],
        },
    ];
    let root_count = subobjects.len() as u32;
    round_trip(md::Record::StateObject {
        id: id(10),
        state_object: md::StateObject {
            base: Some(id(7)),
            desc: md::StateObjectDesc {
                object_type: 4,
                roots: (0..root_count).collect(),
                subobjects,
            },
        },
    });
    round_trip(md::Record::StateObjectIdentifier(
        md::StateObjectIdentifier {
            state_object: id(10),
            kind: md::IdentifierKind::Shader,
            name: "RayGen".to_owned(),
            data: vec![9; 32],
        },
    ));
    round_trip(md::Record::StateObjectIdentifier(
        md::StateObjectIdentifier {
            state_object: id(10),
            kind: md::IdentifierKind::Program,
            name: "Program".to_owned(),
            data: vec![8; 32],
        },
    ));
    round_trip(md::Record::BufferAddress {
        resource: id(1),
        address: 0x1234_5678_9abc_0000,
    });
    round_trip(md::Record::Descriptor {
        frame: 1,
        heap: id(20),
        index: 1,
        descriptor: md::Descriptor::ShaderResourceView {
            resource: None,
            desc: Some(md::SrvDesc {
                format: 0,
                component_mapping: 0x1688,
                dimension: md::SrvDimension::AccelerationStructure {
                    location: Some(address),
                },
            }),
        },
    });

    let commands = vec![
        md::Command::SetStateObject {
            state_object: Some(id(10)),
        },
        md::Command::SetStateObject { state_object: None },
        md::Command::BuildRaytracingAccelerationStructure {
            build: md::AccelerationStructureBuild {
                destination: address,
                inputs: md::AccelerationStructureInputs::BottomLevel {
                    flags: 4,
                    descs_layout: 0,
                    geometries: vec![
                        md::AccelerationStructureGeometry::Triangles {
                            flags: 1,
                            triangles: md::TrianglesGeometry {
                                transform: Some(address),
                                index_format: 57,
                                vertex_format: 6,
                                index_count: 3,
                                vertex_count: 3,
                                index_buffer: Some(address),
                                vertex_buffer: Some(md::BufferStride {
                                    address,
                                    stride: 12,
                                }),
                            },
                        },
                        md::AccelerationStructureGeometry::Aabbs {
                            flags: 0,
                            aabbs: md::AabbGeometry {
                                count: 2,
                                aabbs: Some(md::BufferStride {
                                    address,
                                    stride: 24,
                                }),
                            },
                        },
                        md::AccelerationStructureGeometry::OmmTriangles {
                            flags: 0,
                            triangles: md::TrianglesGeometry {
                                transform: None,
                                index_format: 0,
                                vertex_format: 6,
                                index_count: 3,
                                vertex_count: 3,
                                index_buffer: Some(address),
                                vertex_buffer: Some(md::BufferStride {
                                    address,
                                    stride: 12,
                                }),
                            },
                            linkage: md::OmmLinkage {
                                index_buffer: Some(md::BufferStride { address, stride: 4 }),
                                index_format: 42,
                                base_location: 2,
                                array: Some(address),
                            },
                        },
                    ],
                },
                source: None,
                scratch: Some(md::BufferAddress {
                    resource: id(2),
                    offset: 256,
                }),
                postbuild: vec![md::PostbuildInfo {
                    destination: address,
                    info_type: 0,
                }],
            },
        },
        md::Command::BuildRaytracingAccelerationStructure {
            build: md::AccelerationStructureBuild {
                destination: address,
                inputs: md::AccelerationStructureInputs::OpacityMicromapArray {
                    flags: 1,
                    histogram: vec![
                        md::OmmHistogramEntry {
                            count: 2,
                            subdivision_level: 3,
                            format: 1,
                        },
                        md::OmmHistogramEntry {
                            count: 1,
                            subdivision_level: 4,
                            format: 2,
                        },
                    ],
                    input_buffer: Some(address),
                    per_omm_descs: Some(md::BufferStride { address, stride: 8 }),
                },
                source: None,
                scratch: Some(address),
                postbuild: vec![],
            },
        },
        md::Command::BuildRaytracingAccelerationStructure {
            build: md::AccelerationStructureBuild {
                destination: address,
                inputs: md::AccelerationStructureInputs::TopLevel {
                    flags: 4,
                    descs_layout: 0,
                    num_descs: 1,
                    instance_descs: Some(address),
                },
                source: Some(address),
                scratch: None,
                postbuild: vec![],
            },
        },
        md::Command::EmitRaytracingPostbuildInfo {
            emit: md::AccelerationStructureEmit {
                destination: address,
                info_type: 2,
                sources: vec![address],
            },
        },
        md::Command::CopyRaytracingAccelerationStructure {
            copy: md::AccelerationStructureCopy {
                destination: address,
                source: md::BufferAddress {
                    resource: id(2),
                    offset: 0,
                },
                mode: 1,
            },
        },
        md::Command::DispatchRays {
            desc: md::DispatchRaysDesc {
                ray_generation: Some(md::BufferRange { address, size: 32 }),
                miss: Some(md::BufferRangeStride {
                    address,
                    size: 32,
                    stride: 32,
                }),
                hit_group: Some(md::BufferRangeStride {
                    address,
                    size: 64,
                    stride: 32,
                }),
                callable: None,
                width: 2,
                height: 3,
                depth: 4,
            },
        },
        md::Command::SetProgram {
            program: md::SetProgram::GenericPipeline {
                program_identifier: md::ProgramIdentifier {
                    opaque_data: [1, 2, 3, 4],
                },
            },
        },
        md::Command::SetProgram {
            program: md::SetProgram::RaytracingPipeline {
                program_identifier: md::ProgramIdentifier {
                    opaque_data: [5, 6, 7, 8],
                },
            },
        },
        md::Command::SetProgram {
            program: md::SetProgram::WorkGraph {
                program_identifier: md::ProgramIdentifier {
                    opaque_data: [9, 10, 11, 12],
                },
                flags: 1,
                backing_memory: Some(md::BufferRange {
                    address,
                    size: 4096,
                }),
                node_local_root_arguments_table: Some(md::BufferRangeStride {
                    address,
                    size: 64,
                    stride: 16,
                }),
            },
        },
        md::Command::DispatchGraph {
            input: md::DispatchGraphInput::NodeCpu(md::NodeCpuInput {
                entrypoint_index: 1,
                num_records: 2,
                record_stride: 8,
                records: vec![1; 16],
            }),
        },
        md::Command::DispatchGraph {
            input: md::DispatchGraphInput::NodeGpu(address),
        },
        md::Command::DispatchGraph {
            input: md::DispatchGraphInput::MultiNodeCpu(vec![md::NodeCpuInput {
                entrypoint_index: 0,
                num_records: 1,
                record_stride: 4,
                records: vec![2; 4],
            }]),
        },
        md::Command::DispatchGraph {
            input: md::DispatchGraphInput::MultiNodeGpu(address),
        },
    ];
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::Execute {
            queue: id(20),
            commands,
        },
    });
}

#[test]
fn direct3d_remaining_interface_records_round_trip() {
    let mut resource = texture_resource();
    resource.initial_layout = Some(6);
    resource.castable_formats = vec![28, 29];
    round_trip(md::Record::Resource {
        id: id(3),
        resource,
        created: 1,
    });
    round_trip(md::Record::RootSignature {
        id: id(8),
        root_signature: md::RootSignature {
            node_mask: 1,
            blob: Vec::new(),
            library: Some(md::RootSignatureLibrary {
                blob: vec![1, 2, 3],
                subobject_name: "GlobalSig".to_owned(),
            }),
        },
    });
    round_trip(md::Record::Descriptor {
        frame: 1,
        heap: id(20),
        index: 4,
        descriptor: md::Descriptor::Sampler(md::SamplerDesc {
            filter: 0x55,
            address_u: 1,
            address_v: 2,
            address_w: 3,
            mip_lod_bias: 0.5,
            max_anisotropy: 8,
            comparison_func: 8,
            border_color: md::SamplerBorderColor::Uint([1, 2, 3, 4]),
            min_lod: 0.25,
            max_lod: 4.0,
            flags: 1,
        }),
    });
    round_trip(md::Record::Descriptor {
        frame: 1,
        heap: id(20),
        index: 5,
        descriptor: md::Descriptor::SamplerFeedbackUnorderedAccessView {
            resource: Some(id(3)),
            feedback: Some(id(4)),
        },
    });
    let payload = md::MetaCommandPayload {
        data: vec![0u8; 24],
        references: vec![
            md::MetaCommandReference::BufferAddress {
                offset: 0,
                address: md::BufferAddress {
                    resource: id(1),
                    offset: 16,
                },
            },
            md::MetaCommandReference::CpuDescriptor {
                offset: 8,
                descriptor: md::DescriptorRef {
                    heap: id(20),
                    index: 0,
                },
            },
            md::MetaCommandReference::GpuDescriptor {
                offset: 16,
                descriptor: md::DescriptorRef {
                    heap: id(20),
                    index: 1,
                },
            },
        ],
    };
    round_trip(md::Record::MetaCommand {
        id: id(50),
        meta_command: md::MetaCommand {
            command_id: [7; 16],
            node_mask: 1,
            initial_dirty_state: 4,
            execution_dirty_state: 5,
            stages: vec![
                md::MetaCommandStage {
                    stage: 0,
                    structure_size: 24,
                    parameters: vec![md::MetaCommandParameter {
                        name: "Target".to_owned(),
                        parameter_type: 2,
                        flags: 1,
                        required_resource_state: 8,
                        structure_offset: 8,
                    }],
                },
                md::MetaCommandStage {
                    stage: 1,
                    structure_size: 0,
                    parameters: Vec::new(),
                },
                md::MetaCommandStage {
                    stage: 2,
                    structure_size: 24,
                    parameters: Vec::new(),
                },
            ],
            creation: payload.clone(),
        },
    });
    let render_target = md::RenderPassRenderTarget {
        view: md::DescriptorRef {
            heap: id(20),
            index: 0,
        },
        beginning: md::RenderPassBeginningAccess::Clear(md::ResourceClear::Color {
            format: 28,
            value: [0.0, 0.5, 0.25, 1.0],
        }),
        ending: md::RenderPassEndingAccess::Resolve(md::RenderPassResolve {
            source: id(3),
            destination: id(4),
            subresources: vec![md::RenderPassResolveSubresource {
                source_subresource: 0,
                destination_subresource: 1,
                destination_x: 2,
                destination_y: 3,
                source_rect: md::Rect {
                    left: 1,
                    top: 2,
                    right: 3,
                    bottom: 4,
                },
            }],
            format: 28,
            mode: 1,
            preserve_source: true,
        }),
    };
    let depth = md::RenderPassDepthStencil {
        view: md::DescriptorRef {
            heap: id(20),
            index: 1,
        },
        depth_beginning: md::RenderPassBeginningAccess::Clear(md::ResourceClear::DepthStencil {
            format: 45,
            depth: 1.0,
            stencil: 2,
        }),
        depth_ending: md::RenderPassEndingAccess::Discard,
        stencil_beginning: md::RenderPassBeginningAccess::PreserveLocalRender {
            additional_width: 2,
            additional_height: 3,
        },
        stencil_ending: md::RenderPassEndingAccess::Preserve,
    };
    let commands = vec![
        md::Command::BeginRenderPass {
            render_targets: vec![render_target],
            depth_stencil: Some(depth),
            flags: 1,
        },
        md::Command::EndRenderPass,
        md::Command::AtomicCopyBuffer {
            destination: id(1),
            destination_offset: 8,
            source: id(2),
            source_offset: 16,
            dependencies: vec![md::AtomicCopyDependency {
                resource: id(3),
                subresource: 2,
                range_begin: 4,
                range_end: 64,
            }],
            wide: false,
        },
        md::Command::AtomicCopyBuffer {
            destination: id(1),
            destination_offset: 8,
            source: id(2),
            source_offset: 16,
            dependencies: Vec::new(),
            wide: true,
        },
        md::Command::DiscardResource {
            resource: id(3),
            region: Some(md::DiscardRegion {
                rects: vec![md::Rect {
                    left: 0,
                    top: 0,
                    right: 4,
                    bottom: 4,
                }],
                first_subresource: 0,
                num_subresources: 1,
            }),
        },
        md::Command::DiscardResource {
            resource: id(3),
            region: None,
        },
        md::Command::InitializeMetaCommand {
            meta_command: id(50),
            payload: payload.clone(),
        },
        md::Command::ExecuteMetaCommand {
            meta_command: id(50),
            payload,
        },
    ];
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::Execute {
            queue: id(20),
            commands,
        },
    });
}

#[test]
fn direct3d_agility_records_and_commands_round_trip() {
    round_trip(md::Record::ApplicationIdentity(md::ApplicationIdentity {
        executable: "probe.exe".to_owned(),
        name: "Probe".to_owned(),
        version: 3,
        engine: "Engine".to_owned(),
        engine_version: 4,
        app_id: [9; 16],
    }));
    round_trip(md::Record::AnnotationMode(1));
    round_trip(md::Record::DriverReportedMessages(true));
    round_trip(md::Record::DumpFile(md::DumpFileConfig {
        options: Some(0x41),
        retain: Some(true),
    }));
    round_trip(md::Record::DumpFile(md::DumpFileConfig {
        options: None,
        retain: None,
    }));
    round_trip(md::Record::ShaderCacheSession {
        id: id(40),
        desc: md::ShaderCacheSessionDesc::File {
            files: vec![md::ShaderCacheFileDesc {
                types: 3,
                maximum_size_bytes: 1024,
                path: "shaders.psdb".to_owned(),
            }],
            flags: 0x10,
        },
    });
    round_trip(md::Record::ShaderCacheSession {
        id: id(41),
        desc: md::ShaderCacheSessionDesc::Disk {
            identifier: [5; 16],
            flags: 2,
            directory: "cache".to_owned(),
            maximum_in_memory_cache_size_bytes: 4,
            maximum_in_memory_cache_entries: 8,
            maximum_value_file_size_bytes: 16,
            version: 7,
        },
    });
    round_trip(md::Record::ShaderCacheSession {
        id: id(42),
        desc: md::ShaderCacheSessionDesc::Registered {
            component_name: "dlc".to_owned(),
            flags: 0,
        },
    });
    round_trip(md::Record::ShaderCacheSession {
        id: id(43),
        desc: md::ShaderCacheSessionDesc::Memory {
            identifier: [6; 16],
            flags: 1,
            maximum_in_memory_cache_size_bytes: 2,
            maximum_in_memory_cache_entries: 3,
            version: 8,
        },
    });
    round_trip(md::Record::PsdbBinding {
        object: id(7),
        binding: Some(md::PsdbBinding {
            session: id(40),
            flags: 1,
        }),
    });
    round_trip(md::Record::PsdbBinding {
        object: id(8),
        binding: None,
    });
    round_trip(md::Record::Runtime(md::RuntimeInfo {
        sdk_version: 621,
        library_path: "D3D12\\D3D12Core.dll".to_owned(),
    }));
    round_trip(md::Record::Pipeline {
        id: id(9),
        pipeline: md::PipelineDesc::Stream(Box::new(md::StreamPipeline {
            subobjects: vec![md::PipelineSubobject::Psdb {
                session: Some(id(40)),
                flags: 1,
            }],
        })),
    });
    round_trip(md::Record::StateObject {
        id: id(10),
        state_object: md::StateObject {
            base: None,
            desc: md::StateObjectDesc {
                object_type: 0,
                roots: vec![0],
                subobjects: vec![md::StateSubobject::Psdb {
                    session: Some(id(40)),
                    flags: 0,
                }],
            },
        },
    });
    let box3d = md::Box3D {
        left: 0,
        top: 0,
        front: 0,
        right: 4,
        bottom: 4,
        back: 1,
    };
    let footprint = md::SubresourceFootprint {
        format: 28,
        width: 8,
        height: 8,
        depth: 1,
        row_pitch: 32,
    };
    let commands = vec![
        md::Command::CopyBufferRegions {
            regions: vec![md::BufferRegionCopy {
                destination: id(2),
                destination_offset: 8,
                source: id(1),
                source_offset: 16,
                size: 32,
            }],
        },
        md::Command::CopyTextureRegions {
            copies: vec![
                md::TextureCopyBatch {
                    desc: md::TextureCopyDesc::BufferToTexture {
                        buffer: id(1),
                        texture: id(3),
                        subresource: 0,
                        offset: 64,
                        footprint,
                    },
                    regions: vec![md::TextureCopyRegion {
                        destination_x: 1,
                        destination_y: 2,
                        destination_z: 0,
                        source_box: Some(box3d),
                    }],
                },
                md::TextureCopyBatch {
                    desc: md::TextureCopyDesc::TextureToTexture {
                        destination: id(3),
                        destination_subresource: 0,
                        source: id(3),
                        source_subresource: 0,
                    },
                    regions: Vec::new(),
                },
                md::TextureCopyBatch {
                    desc: md::TextureCopyDesc::TextureToBuffer {
                        buffer: id(2),
                        texture: id(3),
                        subresource: 0,
                        offset: 0,
                        footprint,
                    },
                    regions: Vec::new(),
                },
            ],
        },
        md::Command::CopyResources {
            pairs: vec![md::ResourceCopyPair {
                destination: id(2),
                source: id(1),
            }],
        },
        md::Command::CopyTilesAsync {
            resource: id(3),
            start: md::queue::TileCoordinate {
                x: 1,
                y: 2,
                z: 3,
                subresource: 4,
            },
            region_size: md::queue::TileRegionSize {
                num_tiles: 5,
                use_box: true,
                width: 6,
                height: 7,
                depth: 8,
            },
            buffer: id(1),
            buffer_offset: 9,
            flags: 10,
        },
        md::Command::ResolveSubresourceRegionAsync {
            destination: id(2),
            destination_subresource: 0,
            destination_x: 1,
            destination_y: 2,
            source: id(3),
            source_subresource: 0,
            source_rect: Some(md::Rect {
                left: 0,
                top: 1,
                right: 2,
                bottom: 3,
            }),
            format: 28,
            resolve_mode: 2,
        },
        md::Command::ResolveQueryDataAsync {
            heap: id(30),
            query_type: 1,
            start_index: 0,
            query_count: 2,
            destination: id(2),
            destination_offset: 8,
        },
        md::Command::ClearBoundDepthStencilView {
            flags: 3,
            depth: 0.5,
            stencil: 7,
            regions: vec![box3d],
        },
        md::Command::ClearBoundRenderTargetViews {
            targets: vec![md::BoundRenderTargetClear {
                slot: 2,
                clear_value: [3; 16],
                regions: Some(vec![box3d]),
            }],
        },
        md::Command::ClearTextureSubresources {
            clears: vec![md::ClearTextureDesc {
                texture: id(3),
                subresource_index: 0,
                clear_value: [4; 16],
                format: 28,
                region: Some(box3d),
            }],
        },
        md::Command::FillBuffers {
            fills: vec![md::BufferFillDesc {
                buffer: id(2),
                offset: 8,
                fill_value: [5; 16],
                format: 0,
                raw_pattern_size_in_bytes: 4,
                repeat_count: 3,
            }],
        },
        md::Command::FenceWaitBarrier {
            barriers: vec![md::EnhancedBarrier::Global {
                sync_before: 1,
                sync_after: 2,
                access_before: 0,
                access_after: 0,
            }],
            fences: vec![md::FenceWait {
                fence: id(12),
                value: 6,
            }],
        },
        md::Command::FenceSignalBarrier {
            barriers: Vec::new(),
            fence: id(12),
            value: 7,
        },
        md::Command::LinearAlgebraMatrixConversion {
            conversions: vec![md::LinearAlgebraMatrixConversion {
                dest_size: 256,
                dest_layout: 2,
                dest_stride: 32,
                num_rows: 4,
                num_columns: 8,
                dest_data_type: 8,
                destination: md::BufferAddress {
                    resource: id(1),
                    offset: 128,
                },
                source: md::BufferAddress {
                    resource: id(2),
                    offset: 64,
                },
                source_size: 128,
                source_data_type: 8,
                source_layout: 0,
                source_stride: 32,
            }],
        },
    ];
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::Execute {
            queue: id(20),
            commands,
        },
    });
}

#[test]
fn direct3d_indirect_rtas_copy_descriptors_mlir_and_partial_program_records_round_trip() {
    let address = md::BufferAddress {
        resource: id(1),
        offset: 16,
    };
    let limits = md::RtAsClusterLimits {
        max_arg_count: 4,
        max_geometry_index_value: 8,
        max_unique_geometry_index_and_flags_count_per_cluster: 8,
        max_triangle_count_per_cluster: 256,
        max_unique_vertex_index_count_per_cluster: 256,
        max_total_triangle_count: 1024,
        max_sum_of_unique_vertex_index_counts: 1024,
        max_opacity_micromap_indices_per_cluster: 256,
    };
    let operations = vec![
        md::RtAsOperationDesc {
            inputs: md::RtAsOperationInputs::MoveClusterObjects {
                flags: 0x200,
                max_arg_count: 2,
                mode: 1,
                move_type: 1,
                max_bytes_moved: 65536,
            },
            data: md::RtAsOperationData::Batched(md::RtAsBatchedOperationData {
                address_resolution_flags: 0,
                batch_result_data: Some(address),
                batch_scratch_data: Some(address),
                result_address_array: Some(md::BufferStride {
                    address,
                    stride: 16,
                }),
                result_size_array: Some(md::BufferStride { address, stride: 8 }),
                indirect_argument_array: Some(md::BufferStride {
                    address,
                    stride: 32,
                }),
                indirect_argument_array_size: Some(address),
                tools_info: Some(address),
            }),
        },
        md::RtAsOperationDesc {
            inputs: md::RtAsOperationInputs::BuildBlasFromClas {
                flags: 4,
                max_arg_count: 3,
                mode: 1,
                max_total_clas_count: 12,
                max_clas_count_per_arg: 4,
            },
            data: md::RtAsOperationData::Batched(md::RtAsBatchedOperationData {
                address_resolution_flags: 0x3f,
                batch_result_data: None,
                batch_scratch_data: None,
                result_address_array: None,
                result_size_array: None,
                indirect_argument_array: None,
                indirect_argument_array_size: None,
                tools_info: None,
            }),
        },
        md::RtAsOperationDesc {
            inputs: md::RtAsOperationInputs::BuildClasFromTriangles {
                cluster_limits: limits,
                flags: 0x404,
                mode: 1,
                vertex_format: 14,
                index_format: 2,
                geometry_index_and_flags_index_format: 2,
                opacity_micromap_index_format: 2,
                position_parameter: 11,
            },
            data: md::RtAsOperationData::Batched(md::RtAsBatchedOperationData {
                address_resolution_flags: 0,
                batch_result_data: Some(address),
                batch_scratch_data: None,
                result_address_array: None,
                result_size_array: None,
                indirect_argument_array: None,
                indirect_argument_array_size: None,
                tools_info: None,
            }),
        },
        md::RtAsOperationDesc {
            inputs: md::RtAsOperationInputs::BuildClusterTemplatesFromTriangles {
                cluster_limits: limits,
                flags: 4,
                mode: 1,
                vertex_hint_format: 2,
                vertex_instantiation_format: 14,
                index_format: 2,
                geometry_index_and_flags_index_format: 2,
                opacity_micromap_index_format: 0,
            },
            data: md::RtAsOperationData::Batched(md::RtAsBatchedOperationData {
                address_resolution_flags: 0,
                batch_result_data: Some(address),
                batch_scratch_data: Some(address),
                result_address_array: None,
                result_size_array: None,
                indirect_argument_array: None,
                indirect_argument_array_size: None,
                tools_info: None,
            }),
        },
        md::RtAsOperationDesc {
            inputs: md::RtAsOperationInputs::InstantiateClusterTemplates {
                cluster_limits: limits,
                flags: 4,
                mode: 1,
                vertex_source_format: 2,
            },
            data: md::RtAsOperationData::Batched(md::RtAsBatchedOperationData {
                address_resolution_flags: 0,
                batch_result_data: Some(address),
                batch_scratch_data: None,
                result_address_array: None,
                result_size_array: None,
                indirect_argument_array: None,
                indirect_argument_array_size: None,
                tools_info: None,
            }),
        },
        md::RtAsOperationDesc {
            inputs: md::RtAsOperationInputs::PartitionedTlas {
                flags: 5,
                instance_count: 100,
                max_instance_per_partition_count: 32,
                partition_count: 4,
                max_instance_in_global_partition_count: 8,
            },
            data: md::RtAsOperationData::PartitionedTlas(md::RtAsPartitionedTlasOperationData {
                source: Some(address),
                destination: Some(address),
                scratch: Some(address),
                indirect_operation_count: Some(address),
                indirect_operations: Some(address),
            }),
        },
    ];
    let commands = vec![
        md::Command::CopyDescriptors {
            heap_type: 0,
            ranges: vec![md::CopyDescriptorsRange {
                num_descriptors: 4,
                destination: md::DescriptorRef {
                    heap: id(20),
                    index: 0,
                },
                source: md::DescriptorRef {
                    heap: id(20),
                    index: 8,
                },
            }],
        },
        md::Command::ExecuteIndirectRtasOperations {
            operations,
            flags: 0,
        },
        md::Command::SetProgram {
            program: md::SetProgram::MlirProgram {
                program_identifier: md::ProgramIdentifier {
                    opaque_data: [20, 21, 22, 23],
                },
                flags: 0,
            },
        },
        md::Command::DispatchGraph {
            input: md::DispatchGraphInput::MlirProgram(vec![
                md::MlirProgramBinding {
                    bind_point_index: 0,
                    flags: 1,
                    value: md::MlirProgramBindingValue::GpuVirtualAddress(md::BufferRange {
                        address,
                        size: 256,
                    }),
                },
                md::MlirProgramBinding {
                    bind_point_index: 1,
                    flags: 0,
                    value: md::MlirProgramBindingValue::GpuDescriptor(md::DescriptorRef {
                        heap: id(20),
                        index: 2,
                    }),
                },
                md::MlirProgramBinding {
                    bind_point_index: 2,
                    flags: 0,
                    value: md::MlirProgramBindingValue::Cpu(vec![1, 2, 3, 4]),
                },
            ]),
        },
        md::Command::EnhancedBarriers {
            barriers: vec![md::EnhancedBarrier::DescriptorHeap {
                descriptor: md::DescriptorRef {
                    heap: id(20),
                    index: 0,
                },
                num_descriptors: 8,
                sync_before: 4,
                sync_after: 8,
                access_before: 16,
                access_after: 128,
            }],
        },
    ];
    round_trip(md::Record::Submission {
        frame: 1,
        submission: md::Submission::Execute {
            queue: id(30),
            commands,
        },
    });
    let subobjects = vec![
        md::StateSubobject::GlobalSerializedRootSignature {
            blob: vec![1, 2, 3],
        },
        md::StateSubobject::LocalSerializedRootSignature { blob: vec![4, 5] },
        md::StateSubobject::PartialGraphicsProgram {
            program_name: "VSOnly".to_owned(),
            exports: vec!["VSMain".to_owned()],
            subobjects: vec![0, 1],
            program_type: 1,
        },
        md::StateSubobject::OutputLinkageSignature {
            elements: vec![md::OutputLinkageElement {
                semantic_name: "TEXCOORD".to_owned(),
                semantic_index: 1,
                start_component: 0,
                component_count: 2,
            }],
        },
        md::StateSubobject::PrerasterizationOutputLinkageSignature {
            elements: vec![md::OutputLinkageElement {
                semantic_name: "POSITION".to_owned(),
                semantic_index: 0,
                start_component: 0,
                component_count: 4,
            }],
        },
        md::StateSubobject::PrerasterizationShadersPartialProgramFields {
            exclude_ps: true,
            late_link_input_layout_subobject: false,
        },
        md::StateSubobject::PixelShaderPartialProgramFields {
            line_rasterization_mode: 2,
            forced_sample_count: 4,
            alpha_to_coverage_enable: true,
            dual_source_blend_enable: false,
            late_link_rasterizer_subobject: true,
            late_link_blend_subobject: false,
            late_link_sample_mask_subobject: true,
            late_link_sample_desc_subobject: false,
            late_link_depth_stencil_format_subobject: true,
            late_link_render_target_format_subobject: false,
            late_link_depth_stencil_subobject: true,
        },
        md::StateSubobject::MlirProgram {
            program_name: "Graph".to_owned(),
            bytecode: vec![7, 8, 9, 10],
        },
    ];
    let roots = (0..subobjects.len() as u32).collect();
    round_trip(md::Record::StateObject {
        id: id(40),
        state_object: md::StateObject {
            base: None,
            desc: md::StateObjectDesc {
                object_type: 4,
                roots,
                subobjects,
            },
        },
    });
}

#[test]
fn direct3d_state_object_database_records_round_trip() {
    let pipeline = md::PipelineDesc::Stream(Box::new(md::StreamPipeline {
        subobjects: vec![
            md::PipelineSubobject::SerializedRootSignature(vec![1, 2, 3, 4]),
            md::PipelineSubobject::VertexShader(vec![5, 6, 7]),
            md::PipelineSubobject::Psdb {
                session: Some(id(40)),
                flags: 2,
            },
        ],
    }));
    let state_object = || md::StateObjectDesc {
        object_type: 2,
        roots: vec![0, 1],
        subobjects: vec![
            md::StateSubobject::ExistingCollectionByKey {
                key: b"collection.key".to_vec(),
                exports: vec![md::ShaderExport {
                    name: "VSMain".to_owned(),
                    rename: Some("OldVSMain".to_owned()),
                    flags: 1,
                }],
            },
            md::StateSubobject::GlobalSerializedRootSignature { blob: vec![8, 9] },
        ],
    };
    round_trip(md::Record::StateObject {
        id: id(50),
        state_object: md::StateObject {
            base: None,
            desc: state_object(),
        },
    });
    round_trip(md::Record::StateObjectDatabase {
        id: id(60),
        path: "game.sodb".to_owned(),
        desc: md::StateObjectDatabaseDesc {
            flags: 1,
            journal_mode: Some(2),
            busy_timeout_ms: Some(5000),
        },
    });
    round_trip(md::Record::StateObjectDatabase {
        id: id(61),
        path: "legacy.sodb".to_owned(),
        desc: md::StateObjectDatabaseDesc {
            flags: 0,
            journal_mode: None,
            busy_timeout_ms: None,
        },
    });
    let application = md::StateObjectDatabaseApplication {
        executable: "game.exe".to_owned(),
        name: "Game".to_owned(),
        version: 0x0001_0000_0000_0000,
        engine: "Engine".to_owned(),
        engine_version: 2,
        app_id: Some([7; 16]),
    };
    let operations = vec![
        md::StateObjectDatabaseOperation::SetApplicationDesc {
            application: application.clone(),
        },
        md::StateObjectDatabaseOperation::StorePipelineStateDesc {
            key: b"pipeline.key".to_vec(),
            version: 3,
            pipeline: pipeline.clone(),
        },
        md::StateObjectDatabaseOperation::StorePipelineStateDesc1 {
            groups: vec![
                md::StateObjectDatabaseGroup {
                    key: b"group.a".to_vec(),
                    version: 1,
                },
                md::StateObjectDatabaseGroup {
                    key: b"group.b".to_vec(),
                    version: 4,
                },
            ],
            pipeline: pipeline.clone(),
        },
        md::StateObjectDatabaseOperation::StoreStateObjectDesc {
            key: b"state.key".to_vec(),
            version: 2,
            state_object: state_object(),
            parent_key: Some(b"parent.key".to_vec()),
        },
        md::StateObjectDatabaseOperation::StoreStateObjectDesc1 {
            groups: vec![md::StateObjectDatabaseGroup {
                key: b"state.group".to_vec(),
                version: 5,
            }],
            state_object: state_object(),
            parent_group_key: Some(b"parent.group".to_vec()),
            created_object: Some(id(50)),
            grow_from_object: None,
        },
        md::StateObjectDatabaseOperation::BeginTransaction { kind: 1 },
        md::StateObjectDatabaseOperation::CommitTransaction,
        md::StateObjectDatabaseOperation::RollbackTransaction,
        md::StateObjectDatabaseOperation::Checkpoint {
            mode: 1,
            journal_mode: 2,
            previous_journal_mode: Some(0),
        },
    ];
    for operation in operations {
        round_trip(md::Record::StateObjectDatabaseOperation {
            database: id(60),
            operation,
        });
    }
    let mut without_id = application;
    without_id.app_id = None;
    round_trip(md::Record::StateObjectDatabaseOperation {
        database: id(61),
        operation: md::StateObjectDatabaseOperation::SetApplicationDesc {
            application: without_id,
        },
    });
    round_trip(md::Record::StateObjectDatabaseCapture(
        md::StateObjectDatabaseCapture {
            enabled: true,
            path: Some("capture.sodb".to_owned()),
        },
    ));
    round_trip(md::Record::StateObjectDatabaseCapture(
        md::StateObjectDatabaseCapture {
            enabled: false,
            path: None,
        },
    ));
}

#[test]
fn direct3d_state_object_graphics_subobjects_round_trip_and_reject_pipeline_only() {
    let depth_op = md::DepthStencilOp {
        stencil_fail_op: 1,
        stencil_depth_fail_op: 2,
        stencil_pass_op: 3,
        stencil_func: 4,
    };
    let graphics = vec![
        md::PipelineSubobject::StreamOutput(md::StreamOutput {
            entries: vec![md::StreamOutputEntry {
                stream: 0,
                semantic_name: "SV_Position".to_owned(),
                semantic_index: 0,
                start_component: 0,
                component_count: 4,
                output_slot: 0,
            }],
            buffer_strides: vec![16],
            rasterized_stream: 1,
        }),
        md::PipelineSubobject::Blend(Box::new(md::BlendDesc {
            alpha_to_coverage_enable: true,
            independent_blend_enable: false,
            render_targets: [md::RenderTargetBlend {
                blend_enable: true,
                logic_op_enable: false,
                src_blend: 1,
                dest_blend: 2,
                blend_op: 3,
                src_blend_alpha: 4,
                dest_blend_alpha: 5,
                blend_op_alpha: 6,
                logic_op: 7,
                render_target_write_mask: 0xf,
            }; 8],
        })),
        md::PipelineSubobject::SampleMask(0xffff_ffff),
        md::PipelineSubobject::Rasterizer(md::RasterizerDesc {
            fill_mode: 3,
            cull_mode: 1,
            front_counter_clockwise: true,
            depth_bias: -2,
            depth_bias_clamp: 1.5,
            slope_scaled_depth_bias: 0.5,
            depth_clip_enable: true,
            multisample_enable: false,
            antialiased_line_enable: true,
            forced_sample_count: 2,
            conservative_raster: 1,
        }),
        md::PipelineSubobject::DepthStencil(md::DepthStencilDesc {
            depth_enable: true,
            depth_write_mask: 1,
            depth_func: 2,
            stencil_enable: true,
            stencil_read_mask: 0x0f,
            stencil_write_mask: 0xf0,
            front_face: depth_op,
            back_face: depth_op,
        }),
        md::PipelineSubobject::InputLayout(vec![md::InputElement {
            semantic_name: "POSITION".to_owned(),
            semantic_index: 0,
            format: 16,
            input_slot: 0,
            aligned_byte_offset: 0,
            input_slot_class: 0,
            instance_data_step_rate: 0,
        }]),
        md::PipelineSubobject::IbStripCutValue(2),
        md::PipelineSubobject::PrimitiveTopology(1),
        md::PipelineSubobject::RenderTargetFormats {
            num_render_targets: 2,
            formats: [28, 10, 0, 0, 0, 0, 0, 0],
        },
        md::PipelineSubobject::DepthStencilFormat(45),
        md::PipelineSubobject::SampleDesc {
            count: 4,
            quality: 1,
        },
        md::PipelineSubobject::DepthStencil1(md::DepthStencilDesc1 {
            depth_enable: true,
            depth_write_mask: 1,
            depth_func: 2,
            stencil_enable: false,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            front_face: depth_op,
            back_face: depth_op,
            depth_bounds_test_enable: true,
        }),
        md::PipelineSubobject::ViewInstancing {
            locations: vec![md::ViewInstanceLocation {
                viewport_array_index: 1,
                render_target_array_index: 2,
            }],
            flags: 1,
        },
        md::PipelineSubobject::DepthStencil2(md::DepthStencilDesc2 {
            depth_enable: true,
            depth_write_mask: 1,
            depth_func: 2,
            stencil_enable: true,
            front_face: md::DepthStencilOp1 {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 2,
                stencil_pass_op: 3,
                stencil_func: 4,
                stencil_read_mask: 0x0f,
                stencil_write_mask: 0xf0,
            },
            back_face: md::DepthStencilOp1 {
                stencil_fail_op: 4,
                stencil_depth_fail_op: 3,
                stencil_pass_op: 2,
                stencil_func: 1,
                stencil_read_mask: 0xf0,
                stencil_write_mask: 0x0f,
            },
            depth_bounds_test_enable: true,
        }),
    ];
    let subobjects = graphics
        .into_iter()
        .map(|subobject| md::StateSubobject::Graphics(Box::new(subobject)))
        .collect::<Vec<_>>();
    let roots = (0..subobjects.len() as u32).collect();
    round_trip(md::Record::StateObject {
        id: id(41),
        state_object: md::StateObject {
            base: None,
            desc: md::StateObjectDesc {
                object_type: 4,
                roots,
                subobjects,
            },
        },
    });
    round_trip(md::Record::ObjectNamed {
        id: id(41),
        name: "graphics-program".to_owned(),
    });
    let invalid = md::Record::StateObject {
        id: id(42),
        state_object: md::StateObject {
            base: None,
            desc: md::StateObjectDesc {
                object_type: 4,
                roots: vec![0],
                subobjects: vec![md::StateSubobject::Graphics(Box::new(
                    md::PipelineSubobject::VertexShader(vec![1]),
                ))],
            },
        },
    };
    assert!(matches!(invalid.encode(), Err(Error::UnknownTag { .. })));
}

#[test]
fn direct3d_video_objects_and_commands_round_trip() {
    let decode_config = md::VideoDecodeConfiguration {
        decode_profile: [3; 16],
        bitstream_encryption: 0,
        interlace_type: 0,
    };
    let objects = vec![
        md::VideoObject::Decoder {
            desc: md::VideoDecoderDesc {
                node_mask: 1,
                configuration: decode_config,
            },
            protected_session: None,
        },
        md::VideoObject::DecoderHeap {
            desc: md::VideoDecoderHeapDesc {
                node_mask: 0,
                configuration: decode_config,
                decode_width: 1920,
                decode_height: 1080,
                format: 103,
                frame_rate: md::VideoRational {
                    numerator: 60,
                    denominator: 1,
                },
                bit_rate: 20_000_000,
                max_decode_picture_buffer_count: 8,
            },
            protected_session: Some(id(90)),
        },
        md::VideoObject::Processor {
            node_mask: 0,
            protected_session: None,
            output: md::VideoProcessOutputStreamDesc {
                format: 103,
                color_space: 210,
                alpha_fill_mode: 1,
                alpha_fill_mode_source_stream_index: 0,
                background_color: [0.1, 0.2, 0.3, 1.0],
                frame_rate: md::VideoRational {
                    numerator: 30,
                    denominator: 1,
                },
                enable_stereo: false,
            },
            inputs: vec![md::VideoProcessInputStreamDesc {
                format: 87,
                color_space: 209,
                source_aspect_ratio: md::VideoRational {
                    numerator: 16,
                    denominator: 9,
                },
                destination_aspect_ratio: md::VideoRational {
                    numerator: 16,
                    denominator: 9,
                },
                frame_rate: md::VideoRational {
                    numerator: 30,
                    denominator: 1,
                },
                source_size_range: md::VideoSizeRange {
                    max_width: 3840,
                    max_height: 2160,
                    min_width: 16,
                    min_height: 16,
                },
                destination_size_range: md::VideoSizeRange {
                    max_width: 3840,
                    max_height: 2160,
                    min_width: 16,
                    min_height: 16,
                },
                enable_orientation: true,
                filter_flags: 0x4,
                stereo_format: 1,
                field_type: 0,
                deinterlace_mode: 0,
                enable_alpha_blending: false,
                luma_key: md::VideoLumaKey {
                    enable: true,
                    lower: 0.1,
                    upper: 0.9,
                },
                num_past_frames: 1,
                num_future_frames: 0,
                enable_auto_processing: false,
                configuration_lut: md::VideoLutTransformConfiguration {
                    config_flags: 1,
                    upsampled_chroma_input: 210,
                    format_1dlut: 10,
                    format_3dlut: 10,
                    color_space_3dlut_output: 210,
                    interpolation_3dlut: 1,
                    dimension_3dlut: 3,
                },
            }],
            lut: true,
        },
        md::VideoObject::MotionEstimator {
            desc: md::VideoMotionEstimatorDesc {
                node_mask: 0,
                input_format: 87,
                block_size: 1,
                precision: 0,
                size_range: md::VideoSizeRange {
                    max_width: 1920,
                    max_height: 1080,
                    min_width: 64,
                    min_height: 64,
                },
            },
            protected_session: None,
        },
        md::VideoObject::MotionVectorHeap {
            desc: md::VideoMotionEstimatorDesc {
                node_mask: 0,
                input_format: 87,
                block_size: 0,
                precision: 0,
                size_range: md::VideoSizeRange {
                    max_width: 1920,
                    max_height: 1080,
                    min_width: 64,
                    min_height: 64,
                },
            },
            protected_session: Some(id(91)),
        },
    ];
    for (index, object) in objects.into_iter().enumerate() {
        round_trip(md::Record::Video {
            id: id(70 + index as u32),
            object,
        });
    }
    let decode = md::VideoDecodeInputArguments {
        frame_arguments: vec![md::VideoDecodeFrameArgument {
            argument_type: 0,
            data: vec![1, 2, 3, 4],
        }],
        reference_frames: vec![md::VideoDecodeReferenceFrame {
            texture: Some(id(1)),
            subresource: 2,
        }],
        reference_heaps: Some(vec![Some(id(70))]),
        compressed_bitstream: md::VideoDecodeCompressedBitstream {
            buffer: Some(id(2)),
            offset: 16,
            size: 32,
        },
        heap: Some(id(71)),
    };
    let decode_output = md::VideoDecodeOutputArguments {
        texture: Some(id(3)),
        subresource: 0,
        conversion: md::VideoDecodeConversion {
            enable: true,
            reference_texture: Some(id(4)),
            reference_subresource: 1,
            output_color_space: 210,
            decode_color_space: 209,
            output_width: 1280,
            output_height: 720,
        },
        histograms: Some(vec![
            md::VideoDecodeHistogram {
                offset: 64,
                buffer: Some(id(5)),
            },
            md::VideoDecodeHistogram {
                offset: 128,
                buffer: None,
            },
        ]),
    };
    let lut = md::VideoLutTransform {
        configuration: md::VideoLutTransformConfiguration {
            config_flags: 1,
            upsampled_chroma_input: 210,
            format_1dlut: 10,
            format_3dlut: 10,
            color_space_3dlut_output: 210,
            interpolation_3dlut: 1,
            dimension_3dlut: 3,
        },
        update_flags: 0xf,
        csc_matrix: [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.1, 0.2, 0.3],
        ],
        transform_1dlut: Some(id(6)),
        subresource_1dlut: 0,
        input_spacing_1dlut: Some(id(7)),
        subresource_input_spacing_1dlut: 1,
        transform_3dlut: Some(id(8)),
    };
    let stream = md::VideoProcessInputStream {
        texture: Some(id(1)),
        subresource: 0,
        past_frames: vec![md::VideoProcessSubresource {
            texture: Some(id(9)),
            subresource: 1,
        }],
        future_frames: Vec::new(),
    };
    let commands = vec![
        md::Command::VideoDecodeFrame {
            decoder: id(72),
            output: decode_output,
            input: decode,
        },
        md::Command::VideoProcessFrames {
            processor: id(72),
            output: md::VideoProcessOutputArguments {
                streams: [
                    md::VideoProcessSubresource {
                        texture: Some(id(2)),
                        subresource: 0,
                    },
                    md::VideoProcessSubresource {
                        texture: None,
                        subresource: 0,
                    },
                ],
                target_rectangle: md::Rect {
                    left: 1,
                    top: 2,
                    right: 3,
                    bottom: 4,
                },
            },
            inputs: vec![md::VideoProcessInputArguments {
                streams: [stream.clone(), stream],
                transform: md::VideoProcessTransform {
                    source_rectangle: md::Rect {
                        left: 0,
                        top: 0,
                        right: 16,
                        bottom: 16,
                    },
                    destination_rectangle: md::Rect {
                        left: 0,
                        top: 0,
                        right: 32,
                        bottom: 32,
                    },
                    orientation: 0,
                },
                flags: 1,
                rate: md::VideoProcessInputRate {
                    output_index: 0,
                    input_frame_or_field: 1,
                },
                filter_levels: std::array::from_fn(|index| index as i32),
                alpha_blending: md::VideoProcessAlphaBlending {
                    enable: true,
                    alpha: 0.5,
                },
                field_type: 0,
                lut: Some(lut),
            }],
        },
        md::Command::VideoEstimateMotion {
            estimator: id(73),
            output: md::VideoMotionEstimatorOutput {
                motion_vector_heap: Some(id(74)),
            },
            input: md::VideoMotionEstimatorInput {
                input_texture: Some(id(1)),
                input_subresource: 0,
                reference_texture: Some(id(2)),
                reference_subresource: 0,
                hint_heap: Some(id(74)),
            },
        },
        md::Command::VideoResolveMotionVectorHeap {
            output: md::VideoResolveMotionVectorHeapOutput {
                motion_vector_texture: Some(id(3)),
                coordinate: md::VideoResourceCoordinate {
                    x: 4,
                    y: 5,
                    z: 6,
                    subresource: 7,
                },
            },
            input: md::VideoResolveMotionVectorHeapInput {
                motion_vector_heap: Some(id(74)),
                pixel_width: 64,
                pixel_height: 32,
            },
        },
    ];
    for command in commands {
        let mut writer = Writer::new();
        command.encode(&mut writer).unwrap();
        let mut reader = lampas_core::binary::Reader::new(writer.as_slice());
        let decoded = md::Command::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        assert_eq!(decoded, command);
    }
}

#[test]
fn direct3d_video_encode_extension_and_cpu_resolve_round_trip() {
    let h264_config = md::VideoEncoderCodecConfiguration::H264 {
        flags: 4,
        direct_mode: 1,
        deblocking_mode: 2,
    };
    let h264_sequence = md::VideoEncoderSequenceControl {
        flags: 0,
        intra_refresh: md::VideoEncoderIntraRefresh {
            mode: 0,
            duration: 0,
        },
        rate_control: md::VideoEncoderRateControl {
            mode: 1,
            flags: 0x40,
            configuration: Some(md::VideoEncoderRateControlConfig::Cqp1(
                md::VideoEncoderCqp1 {
                    intracoded_qp: 24,
                    prev_ref_qp: 26,
                    bidirectional_ref_qp: 28,
                    quality_vs_speed: 50,
                },
            )),
            target_frame_rate: md::VideoRational {
                numerator: 60,
                denominator: 1,
            },
        },
        resolution: md::VideoEncoderResolution {
            width: 1280,
            height: 720,
        },
        layout_mode: 0,
        subregions: md::VideoEncoderSubregionLayout::None,
        gop: md::VideoEncoderGopStructure::H264 {
            gop_length: 30,
            p_picture_period: 1,
            pic_order_cnt_type: 0,
            log2_max_frame_num_minus4: 4,
            log2_max_pic_order_cnt_lsb_minus4: 4,
        },
    };
    let h264_picture = md::VideoEncoderH264PictureData {
        flags: 0,
        frame_type: 3,
        pic_parameter_set_id: 0,
        idr_pic_id: 1,
        picture_order_count_number: 0,
        frame_decoding_order_number: 0,
        temporal_layer_index: 0,
        list0_reference_frames: vec![0],
        list1_reference_frames: Vec::new(),
        reference_frames: vec![md::VideoEncoderH264ReferenceDescriptor {
            reconstructed_picture_resource_index: 0,
            is_long_term_reference: false,
            long_term_picture_idx: 0,
            picture_order_count_number: 0,
            frame_decoding_order_number: 0,
            temporal_layer_index: 0,
        }],
        adaptive_ref_pic_marking_mode_flag: 0,
        ref_pic_marking_operations: vec![md::VideoEncoderH264MarkingOperation {
            memory_management_control_operation: 0,
            difference_of_pic_nums_minus1: 0,
            long_term_pic_num: 0,
            long_term_frame_idx: 0,
            max_long_term_frame_idx_plus1: 0,
        }],
        list0_ref_pic_modifications: vec![md::VideoEncoderH264ListModification {
            modification_of_pic_nums_idc: 0,
            abs_diff_pic_num_minus1: 0,
            long_term_pic_num: 0,
        }],
        list1_ref_pic_modifications: Vec::new(),
        qp_map: vec![24],
    };
    let h264_data = md::VideoEncoderPictureData::H264(Box::new(h264_picture.clone()));
    let reference_frames = vec![md::VideoEncoderReferenceFrame {
        texture: Some(id(1)),
        subresource: 0,
    }];
    let base_input = md::VideoEncoderInputArguments {
        sequence: h264_sequence.clone(),
        picture: md::VideoEncoderPictureControl {
            intra_refresh_frame_index: 0,
            flags: 1,
            data: h264_data.clone(),
            reference_frames: reference_frames.clone(),
        },
        input_frame: Some(id(2)),
        input_subresource: 0,
        current_frame_bitstream_metadata_size: 4096,
    };
    let base_output = md::VideoEncoderOutputArguments {
        bitstream: md::VideoEncoderFullFrameBitstream {
            buffer: Some(id(3)),
            frame_start_offset: 128,
        },
        reconstructed_picture: md::VideoEncoderReconstructedPicture {
            texture: Some(id(4)),
            subresource: 0,
        },
        output_metadata: md::VideoEncoderMetadataBuffer {
            buffer: Some(id(5)),
            offset: 64,
        },
    };
    let encoder = md::VideoObject::Encoder {
        desc: md::VideoEncoderDesc {
            node_mask: 0,
            flags: 0,
            codec: md::VIDEO_ENCODER_CODEC_H264,
            profile: 0,
            input_format: 103,
            configuration: h264_config,
            max_motion_estimation_precision: 0,
        },
        protected_session: Some(id(90)),
    };
    let heap = md::VideoObject::EncoderHeap {
        desc: md::VideoEncoderHeapDesc {
            node_mask: 0,
            flags: 0,
            codec: md::VIDEO_ENCODER_CODEC_H264,
            profile: 0,
            level: md::VideoEncoderLevel::H264(4),
            resolutions: vec![md::VideoEncoderResolution {
                width: 1280,
                height: 720,
            }],
            pow2_downscale_factor: Some(1),
        },
        protected_session: Some(id(90)),
    };
    let extension = md::VideoObject::ExtensionCommand {
        desc: md::VideoExtensionCommandDesc {
            node_mask: 0,
            command_id: [7; 16],
        },
        parameters: md::VideoParameterPayload::new(
            vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
            vec![md::VideoParameterReference {
                offset: 2,
                resource: id(2),
            }],
        )
        .unwrap(),
        protected_session: None,
    };
    for (index, object) in [encoder, heap, extension].into_iter().enumerate() {
        round_trip(md::Record::Video {
            id: id(100 + index as u32),
            object,
        });
    }
    let resolve_input = md::VideoEncoderResolveMetadataInput {
        codec: md::VIDEO_ENCODER_CODEC_H264,
        profile: 0,
        input_format: 103,
        resolution: md::VideoEncoderResolution {
            width: 1280,
            height: 720,
        },
        hw_metadata: md::VideoEncoderMetadataBuffer {
            buffer: Some(id(5)),
            offset: 64,
        },
    };
    let resolve_output = md::VideoEncoderResolveMetadataOutput {
        resolved_layout: md::VideoEncoderMetadataBuffer {
            buffer: Some(id(6)),
            offset: 0,
        },
    };
    let resolve_input1 = md::VideoEncoderResolveMetadataInput1 {
        codec: md::VIDEO_ENCODER_CODEC_H264,
        profile: 0,
        input_format: 103,
        resolution: md::VideoEncoderResolution {
            width: 1280,
            height: 720,
        },
        hw_metadata: md::VideoEncoderMetadataBuffer {
            buffer: Some(id(5)),
            offset: 64,
        },
        optional_metadata: 5,
        configuration: Some(h264_config),
    };
    let resolve_output1 = md::VideoEncoderResolveMetadataOutput1 {
        resolved_layout: md::VideoEncoderMetadataBuffer {
            buffer: Some(id(6)),
            offset: 0,
        },
        output_qp_map: Some(id(7)),
        output_satd_map: Some(id(8)),
        output_bit_allocation_map: Some(id(9)),
        resolved_frame_psnr: Some(md::VideoEncoderMetadataBuffer {
            buffer: Some(id(10)),
            offset: 16,
        }),
        resolved_subregions_psnr: None,
    };
    let input_layout_input = md::VideoEncoderResolveInputLayoutInput {
        session: md::VideoEncoderInputMapSessionInfo {
            codec: md::VIDEO_ENCODER_CODEC_H264,
            profile: 0,
            level: md::VideoEncoderLevel::H264(4),
            input_format: 103,
            resolution: md::VideoEncoderResolution {
                width: 1280,
                height: 720,
            },
            configuration: h264_config,
            subregion_layout_mode: 0,
            subregion_layout: md::VideoEncoderSubregionLayout::Slices(4),
        },
        data: md::VideoEncoderInputMapData::MotionVectors(md::VideoEncoderMotionVectorInputMap {
            motion_search_mode: 1,
            search_deviation_limit: 8,
            hints_per_pixel: 1,
            motion_vector_maps: vec![Some(id(11))],
            motion_vector_map_subresources: vec![0],
            motion_vector_maps_metadata: vec![None],
            motion_vector_maps_metadata_subresources: vec![0],
            motion_unit_precision: 1,
            picture_control_configuration: Some(Box::new(h264_data.clone())),
        }),
    };
    let input_layout_output = md::VideoEncoderResolveInputLayoutOutput {
        layout_buffer: Some(id(12)),
    };
    let payload = md::VideoParameterPayload::new(
        vec![9, 8, 7, 6, 5, 4, 3, 2],
        vec![md::VideoParameterReference {
            offset: 0,
            resource: id(3),
        }],
    )
    .unwrap();
    let commands = vec![
        md::Command::VideoEncodeFrame {
            encoder: id(100),
            heap: id(101),
            output: base_output,
            input: base_input,
        },
        md::Command::VideoEncodeFrame1 {
            encoder: id(100),
            heap: id(101),
            output: md::VideoEncoderOutputArguments1 {
                bitstream: md::VideoEncoderBitstreamOutput::Subregions {
                    buffer_mode: 1,
                    subregions: vec![md::VideoEncoderSubregionBitstream {
                        base_offset: 32,
                        bitstream: Some(id(3)),
                        size: Some(id(13)),
                        offset_buffer: Some(id(14)),
                        fence: Some(id(15)),
                        fence_value: 6,
                    }],
                },
                reconstructed_picture: md::VideoEncoderReconstructedPicture {
                    texture: Some(id(4)),
                    subresource: 0,
                },
                output_metadata: md::VideoEncoderMetadataBuffer {
                    buffer: Some(id(5)),
                    offset: 64,
                },
                frame_analysis_reconstructed_picture: Some(md::VideoEncoderReconstructedPicture {
                    texture: Some(id(16)),
                    subresource: 0,
                }),
            },
            input: md::VideoEncoderInputArguments1 {
                sequence: h264_sequence.clone(),
                picture: md::VideoEncoderPictureControl1 {
                    intra_refresh_frame_index: 0,
                    flags: 1,
                    data: h264_data,
                    reference_frames,
                    motion_vectors: Some(md::VideoEncoderFrameMotionVectors::Cpu(
                        md::VideoEncoderMoveRegions {
                            motion_search_mode: 1,
                            search_deviation_limit: 4,
                            source_dpb_frame_reference: 0,
                            motion_unit_precision: 0,
                            flags: 1,
                            regions: vec![md::VideoEncoderMoveRect {
                                source_x: 1,
                                source_y: 2,
                                dest_left: 3,
                                dest_top: 4,
                                dest_right: 5,
                                dest_bottom: 6,
                            }],
                        },
                    )),
                    dirty_regions: Some(md::VideoEncoderDirtyRegions::Cpu {
                        full_frame_identical: false,
                        map_values_type: 0,
                        source_dpb_frame_reference: 0,
                        rects: vec![md::Rect {
                            left: 0,
                            top: 0,
                            right: 16,
                            bottom: 16,
                        }],
                    }),
                    quantization_texture_map: Some(id(17)),
                    frame_analysis: Some(md::VideoEncoderFrameAnalysis {
                        downscaled_frame: Some(id(18)),
                        subresource: 0,
                        downscaled_references: vec![md::VideoEncoderReferenceFrame {
                            texture: Some(id(1)),
                            subresource: 0,
                        }],
                    }),
                },
                input_frame: Some(id(2)),
                input_subresource: 0,
                current_frame_bitstream_metadata_size: 4096,
                optional_metadata: 5,
            },
        },
        md::Command::VideoResolveEncoderOutputMetadata {
            input: resolve_input,
            output: resolve_output,
        },
        md::Command::VideoResolveEncoderOutputMetadata1 {
            input: resolve_input1,
            output: resolve_output1,
        },
        md::Command::VideoResolveEncoderInputParamLayout {
            output: input_layout_output,
            input: input_layout_input,
        },
        md::Command::VideoInitializeExtensionCommand {
            extension_command: id(102),
            parameters: payload.clone(),
        },
        md::Command::VideoExecuteExtensionCommand {
            extension_command: id(102),
            parameters: payload.clone(),
        },
        md::Command::VideoSetProtectedSession {
            session: Some(id(90)),
        },
        md::Command::VideoSetProtectedSession { session: None },
    ];
    for command in commands {
        let mut writer = Writer::new();
        command.encode(&mut writer).unwrap();
        let mut reader = lampas_core::binary::Reader::new(writer.as_slice());
        let decoded = md::Command::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        assert_eq!(decoded, command);
    }
    let cpu_input = md::VideoEncoderCpuResolveInput {
        resolution: md::VideoEncoderResolution {
            width: 1280,
            height: 720,
        },
        hw_metadata: md::VideoEncoderMetadataBuffer {
            buffer: Some(id(5)),
            offset: 64,
        },
        optional_metadata: 1,
        configuration: h264_config,
    };
    let cpu_output = md::VideoEncoderCpuResolveOutput {
        resolved_layout_metadata: md::VideoEncoderCpuResolveBuffer::new(4, vec![1, 2, 3, 4])
            .unwrap(),
        output_qp_map: md::VideoEncoderCpuResolveBuffer::new(2, vec![5, 6]).unwrap(),
        output_satd_map: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new()).unwrap(),
        output_bit_allocation_map: md::VideoEncoderCpuResolveBuffer::new(1, vec![7]).unwrap(),
        resolved_frame_psnr_data: md::VideoEncoderCpuResolveBuffer::new(12, vec![8; 12]).unwrap(),
        resolved_subregions_psnr_data: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new())
            .unwrap(),
    };
    for submission in [
        md::Submission::VideoEncoderCpuResolve {
            encoder: id(100),
            input: cpu_input,
            output: cpu_output,
        },
        md::Submission::VideoDeviceExecuteExtensionCommand {
            extension_command: id(102),
            parameters: payload,
            output: md::VideoParameterPayload::new(vec![1, 2, 3], Vec::new()).unwrap(),
        },
    ] {
        let mut writer = Writer::new();
        submission.encode(&mut writer).unwrap();
        let mut reader = lampas_core::binary::Reader::new(writer.as_slice());
        let decoded = md::Submission::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        assert_eq!(decoded, submission);
    }
    let mut metadata_bytes = Vec::new();
    metadata_bytes.extend_from_slice(&1u64.to_le_bytes());
    for index in 0..6u64 {
        metadata_bytes.extend_from_slice(&(index + 2).to_le_bytes());
    }
    metadata_bytes.extend_from_slice(&4096u64.to_le_bytes());
    metadata_bytes.extend_from_slice(&1u64.to_le_bytes());
    metadata_bytes.extend_from_slice(&512u64.to_le_bytes());
    metadata_bytes.extend_from_slice(&256u64.to_le_bytes());
    metadata_bytes.extend_from_slice(&64u64.to_le_bytes());
    let metadata = md::VideoEncoderOutputMetadata::parse(&metadata_bytes).unwrap();
    assert_eq!(metadata.encode_error_flags, 1);
    assert_eq!(metadata.statistics.average_qp, 2);
    assert_eq!(metadata.statistics.average_motion_estimation_y_direction, 7);
    assert_eq!(metadata.encoded_bitstream_written_bytes_count, 4096);
    assert_eq!(metadata.written_subregions_count, 1);
    assert_eq!(metadata.subregions[0].size, 512);
    assert_eq!(metadata.subregions[0].start_offset, 256);
    assert_eq!(metadata.subregions[0].header_size, 64);
}

#[test]
fn dred_fault_record_round_trips_breadcrumbs_and_page_fault_allocations() {
    let report = md::D3dFaultReport {
        frame: Some(3),
        event: None,
        operation: "GetDeviceRemovedReason".to_owned(),
        reason: 0x887A_0005_u32 as i32,
        device_state: 7,
        breadcrumbs: vec![md::D3dAutoBreadcrumb {
            command_list: "list".to_owned(),
            command_queue: "queue".to_owned(),
            breadcrumb_count: 2,
            last_breadcrumb: Some(1),
            operations: vec![3, 4],
        }],
        page_fault: Some(md::D3dPageFault {
            address: 0x1000,
            flags: 1,
            existing_allocations: vec![md::D3dDredAllocation {
                name: "buffer".to_owned(),
                allocation_type: 34,
            }],
            recent_freed_allocations: vec![md::D3dDredAllocation {
                name: "heap".to_owned(),
                allocation_type: 25,
            }],
        }),
        debug_messages: Vec::new(),
        call_stack: lampas_core::CallStack {
            frames: vec![lampas_core::StackFrame {
                module: "probe.exe".to_owned(),
                offset: 0x4400,
            }],
        },
    };
    let record = md::Record::Fault(report.clone());
    assert_eq!(record.chunk_id(), lampas_format::ids::D3D_FAULT);
    round_trip(record);
    let bytes = md::Record::Fault(report.clone()).encode().unwrap();
    let decoded = md::Record::decode(lampas_format::ids::D3D_FAULT, &bytes).unwrap();
    assert_eq!(decoded, md::Record::Fault(report));
}

#[test]
fn direct3d_debug_break_capability_and_flag_names_round_trip() {
    let support = md::DebugBreakSupport {
        halt_supported: true,
        live_debugging_supported: false,
        cpu_supported: true,
    };
    let record = md::Record::DebugBreakSupport(support);
    assert_eq!(record.chunk_id(), lampas_format::ids::D3D_DEBUG_BREAK);
    let bytes = record.encode().unwrap();
    assert_eq!(
        md::Record::decode(lampas_format::ids::D3D_DEBUG_BREAK, &bytes).unwrap(),
        record
    );
    assert_eq!(
        md::names::pipeline_state_flags(md::names::PIPELINE_STATE_FLAG_DEBUG_BREAK_FORCE_NOP),
        "DEBUG_BREAK_FORCE_NOP"
    );
    assert_eq!(
        md::names::state_object_flags(md::names::STATE_OBJECT_FLAG_DEBUG_BREAK_ALWAYS_BREAK),
        "DEBUG_BREAK_ALWAYS_BREAK"
    );
}

#[test]
fn direct3d_depth_uav_capability_and_resource_rules_round_trip() {
    let capabilities = md::DepthUavSupport {
        supported: true,
        d32s8_interleaved: true,
    };
    let record = md::Record::DepthUavSupport(capabilities);
    assert_eq!(record.chunk_id(), lampas_format::ids::D3D_DEPTH_UAV);
    let bytes = record.encode().unwrap();
    assert_eq!(
        md::Record::decode(lampas_format::ids::D3D_DEPTH_UAV, &bytes).unwrap(),
        record
    );

    let depth = |format, sample_count, dimension, flags| md::ResourceDesc {
        name: String::new(),
        heap: md::HeapType::Default,
        heap_flags: 0,
        alignment: 0,
        flags,
        initial_state: 0,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: None,
        kind: md::ResourceKind::Texture(md::TextureDesc {
            dimension,
            width: 8,
            height: 8,
            depth_or_array_size: 1,
            mip_levels: 1,
            format,
            sample_count,
            sample_quality: 0,
            layout: 0,
            layout_guid: None,
            sampler_feedback_mip_region: [0, 0, 0],
        }),
        placement: md::ResourcePlacement::Committed,
    };
    let both = md::RESOURCE_FLAG_ALLOW_DEPTH_STENCIL | md::RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    assert!(md::ResourceDesc::supports_depth_uav(&depth(
        39,
        1,
        md::TextureDimension::Texture2D,
        both
    )));
    assert!(md::ResourceDesc::supports_depth_uav(&depth(
        53,
        1,
        md::TextureDimension::Texture1D,
        both
    )));
    assert!(md::ResourceDesc::supports_depth_uav(&depth(
        19,
        1,
        md::TextureDimension::Texture2D,
        both
    )));
    assert!(!md::ResourceDesc::supports_depth_uav(&depth(
        19,
        1,
        md::TextureDimension::Texture2D,
        md::RESOURCE_FLAG_ALLOW_DEPTH_STENCIL
    )));
    assert!(!md::ResourceDesc::supports_depth_uav(&depth(
        19,
        4,
        md::TextureDimension::Texture2D,
        both
    )));
    assert!(!md::ResourceDesc::supports_depth_uav(&depth(
        19,
        1,
        md::TextureDimension::Texture3D,
        both
    )));
    assert!(!md::ResourceDesc::supports_depth_uav(&depth(
        45,
        1,
        md::TextureDimension::Texture2D,
        both
    )));
}

#[test]
fn direct3d_byte_offset_view_capability_and_descriptors_round_trip() {
    let record = md::Record::ByteOffsetViewsSupport(md::ByteOffsetViewsSupport { supported: true });
    assert_eq!(record.chunk_id(), lampas_format::ids::D3D_BYTE_OFFSET_VIEW);
    let bytes = record.encode().unwrap();
    assert_eq!(
        md::Record::decode(lampas_format::ids::D3D_BYTE_OFFSET_VIEW, &bytes).unwrap(),
        record
    );
    let heap = ObjectId::from_raw(9);
    let srv = md::Record::Descriptor {
        frame: 1,
        heap,
        index: 0,
        descriptor: md::Descriptor::ShaderResourceView {
            resource: Some(ObjectId::from_raw(1)),
            desc: Some(md::SrvDesc {
                format: 41,
                component_mapping: 0x1688,
                dimension: md::SrvDimension::BufferByteOffset {
                    offset: 16,
                    size: 0,
                    structure_byte_stride: 12,
                    flags: 0,
                },
            }),
        },
    };
    let bytes = srv.encode().unwrap();
    assert_eq!(md::Record::decode(srv.chunk_id(), &bytes).unwrap(), srv);
    let uav = md::Record::Descriptor {
        frame: 1,
        heap,
        index: 1,
        descriptor: md::Descriptor::UnorderedAccessView {
            resource: Some(ObjectId::from_raw(2)),
            counter_resource: None,
            desc: Some(md::UavDesc {
                format: 41,
                dimension: md::UavDimension::BufferByteOffset {
                    offset: 32,
                    size: 64,
                    structure_byte_stride: 4,
                    counter_offset: 8,
                    flags: 1,
                },
            }),
        },
    };
    let bytes = uav.encode().unwrap();
    assert_eq!(md::Record::decode(uav.chunk_id(), &bytes).unwrap(), uav);
}

#[test]
fn direct3d_variable_group_shared_and_raytracing2_capabilities_round_trip() {
    let limits = md::VariableGroupSharedLimits {
        compute: 65536,
        amplification: 49152,
        mesh: 40960,
    };
    let record = md::Record::VariableGroupSharedLimits(limits);
    assert_eq!(record.chunk_id(), lampas_format::ids::D3D_GROUP_SHARED);
    let bytes = record.encode().unwrap();
    assert_eq!(
        md::Record::decode(lampas_format::ids::D3D_GROUP_SHARED, &bytes).unwrap(),
        record
    );
    let support = md::Raytracing2Support {
        clusters_and_ptlas_supported: true,
        template_instance_prefers_compressed1: false,
    };
    let record = md::Record::Raytracing2Support(support);
    assert_eq!(record.chunk_id(), lampas_format::ids::D3D_RAYTRACING2);
    let bytes = record.encode().unwrap();
    assert_eq!(
        md::Record::decode(lampas_format::ids::D3D_RAYTRACING2, &bytes).unwrap(),
        record
    );
}

#[test]
fn direct3d_clustered_geometry_flag_names_render() {
    assert_eq!(
        md::names::pipeline_state_flags(
            md::names::PIPELINE_STATE_FLAG_RAYQUERY_ALLOW_CLUSTERED_GEOMETRY_ON_PRE_SM69_SHADERS
        ),
        "RAYQUERY_ALLOW_CLUSTERED_GEOMETRY_ON_PRE_SM69_SHADERS"
    );
    assert_eq!(
        md::names::state_object_flags(
            md::names::STATE_OBJECT_FLAG_RAYQUERY_ALLOW_CLUSTERED_GEOMETRY_ON_PRE_SM69_SHADERS
        ),
        "RAYQUERY_ALLOW_CLUSTERED_GEOMETRY_ON_PRE_SM69_SHADERS"
    );
    assert_eq!(
        md::names::raytracing_pipeline_flags(
            md::names::RAYTRACING_PIPELINE_FLAG_ALLOW_CLUSTERED_GEOMETRY | 0x400
        ),
        "ALLOW_OPACITY_MICROMAPS|ALLOW_CLUSTERED_GEOMETRY"
    );
}
