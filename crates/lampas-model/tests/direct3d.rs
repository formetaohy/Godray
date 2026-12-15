use lampas_core::ObjectId;
use lampas_core::binary::Writer;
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
fn direct3d_records_round_trip() {
    round_trip(md::Record::CaptureInfo(md::CaptureInfo {
        tool_version: "0.1.0".to_owned(),
        feature_level: 0xc000,
        executable: "probe.exe".to_owned(),
        started_unix_seconds: 7,
        process_id: 42,
    }));
    round_trip(md::Record::Device(md::DeviceInfo {
        name: "adapter".to_owned(),
        adapter_luid: 0x1234_5678_9abc_def0,
    }));
    for heap in [
        md::HeapType::Default,
        md::HeapType::Upload,
        md::HeapType::Readback,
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
            border_color: [0.0, 0.0, 0.0, 0.0],
            min_lod: 0.0,
            max_lod: 1.0,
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
            counters: 1,
            values: vec![100, 200],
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
    round_trip(md::Record::Blocker("blocked".to_owned()));
    round_trip(md::Record::Warning("warning".to_owned()));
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
    writer.u8(9);
    let bytes = writer.finish();
    assert!(matches!(
        md::Record::decode(lampas_format::ids::D3D_SUBMISSION, &bytes),
        Err(Error::UnknownTag {
            kind: "direct3d submission",
            value: 9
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
