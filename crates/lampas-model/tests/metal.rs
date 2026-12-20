use lampas_core::{Architecture, CaptureEnvironment, ObjectId, OperatingSystem};
use lampas_format::ids;
use lampas_model::ContentStage;
use lampas_model::metal as md;

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn sample_command(index: usize) -> md::Command {
    match index {
        0 => md::Command::BeginRenderPass(md::RenderPassDesc {
            color_attachments: vec![
                Some(md::RenderPassAttachment {
                    texture: id(10),
                    level: 1,
                    slice: 2,
                    depth_plane: 0,
                    load_action: 2,
                    store_action: 1,
                    clear_color: [0.25, 0.5, 0.75, 1.0],
                    clear_depth: 0.0,
                    clear_stencil: 0,
                    resolve_texture: Some(id(11)),
                    resolve_level: 0,
                    resolve_slice: 0,
                    resolve_depth_plane: 0,
                }),
                None,
            ],
            depth_attachment: Some(md::RenderPassAttachment {
                texture: id(12),
                level: 0,
                slice: 0,
                depth_plane: 0,
                load_action: 2,
                store_action: 1,
                clear_color: [0.0; 4],
                clear_depth: 1.0,
                clear_stencil: 0,
                resolve_texture: None,
                resolve_level: 0,
                resolve_slice: 0,
                resolve_depth_plane: 0,
            }),
            stencil_attachment: None,
            render_target_width: 2,
            render_target_height: 3,
            render_target_array_length: 0,
            default_raster_sample_count: 0,
            visibility_result_buffer: Some(id(1)),
            encoder_options: 0,
            support_color_attachment_mapping: false,
        }),
        1 => md::Command::BeginCompute,
        2 => md::Command::BeginBlit,
        3 => md::Command::EndEncoding,
        4 => md::Command::SetRenderPipelineState(Some(id(20))),
        5 => md::Command::SetComputePipelineState(None),
        6 => md::Command::SetVertexBuffer {
            index: 1,
            resource: Some(id(30)),
            offset: 8,
        },
        7 => md::Command::SetFragmentBuffer {
            index: 2,
            resource: None,
            offset: 0,
        },
        8 => md::Command::SetVertexBytes {
            index: 0,
            data: vec![1, 2, 3, 4],
        },
        9 => md::Command::SetFragmentBytes {
            index: 1,
            data: vec![5, 6, 7, 8],
        },
        10 => md::Command::SetVertexTexture {
            index: 0,
            texture: Some(id(10)),
        },
        11 => md::Command::SetFragmentTexture {
            index: 1,
            texture: None,
        },
        12 => md::Command::SetVertexSampler {
            index: 0,
            sampler: Some(id(40)),
        },
        13 => md::Command::SetFragmentSampler {
            index: 0,
            sampler: None,
        },
        14 => md::Command::SetComputeBuffer {
            index: 0,
            resource: Some(id(30)),
            offset: 16,
        },
        15 => md::Command::SetComputeBytes {
            index: 1,
            data: vec![9, 10],
        },
        16 => md::Command::SetComputeTexture {
            index: 0,
            texture: Some(id(10)),
        },
        17 => md::Command::SetComputeSampler {
            index: 0,
            sampler: Some(id(40)),
        },
        18 => md::Command::SetViewport(md::Viewport {
            origin_x: 1.0,
            origin_y: 2.0,
            width: 3.0,
            height: 4.0,
            znear: 0.0,
            zfar: 1.0,
        }),
        19 => md::Command::SetScissorRect(md::ScissorRect {
            x: 1,
            y: 2,
            width: 3,
            height: 4,
        }),
        20 => md::Command::SetDepthStencilState(Some(id(50))),
        21 => md::Command::SetBlendColor([0.1, 0.2, 0.3, 0.4]),
        22 => md::Command::SetCullMode(2),
        23 => md::Command::SetFrontFacingWinding(1),
        24 => md::Command::SetTriangleFillMode(1),
        25 => md::Command::DrawPrimitives(md::DrawArguments {
            primitive_type: 3,
            vertex_start: 1,
            vertex_count: 4,
            instance_count: 2,
            base_instance: 1,
        }),
        26 => md::Command::DrawIndexedPrimitives(md::DrawIndexedArguments {
            primitive_type: 3,
            index_count: 6,
            index_type: 1,
            index_buffer: Some(id(30)),
            index_buffer_offset: 12,
            instance_count: 1,
            base_vertex: -2,
            base_instance: 3,
        }),
        27 => md::Command::DispatchThreadgroups {
            groups: [2, 3, 4],
            threads_per_threadgroup: [8, 4, 1],
        },
        28 => md::Command::DispatchThreads {
            threads: [16, 16, 1],
            threads_per_threadgroup: [8, 8, 1],
        },
        29 => md::Command::CopyBufferToBuffer {
            source: id(30),
            source_offset: 4,
            destination: id(31),
            destination_offset: 8,
            size: 16,
        },
        30 => md::Command::FillBuffer {
            buffer: id(31),
            location: 2,
            length: 6,
            value: 0xab,
        },
        31 => md::Command::DrawPrimitivesIndirect {
            primitive_type: 3,
            indirect_buffer: id(30),
            indirect_buffer_offset: 16,
        },
        32 => md::Command::DrawIndexedPrimitivesIndirect {
            primitive_type: 3,
            index_type: 1,
            index_buffer: Some(id(30)),
            index_buffer_offset: 8,
            indirect_buffer: id(31),
            indirect_buffer_offset: 24,
        },
        33 => md::Command::ExecuteIndirect {
            buffer: id(33),
            range: md::IndirectRange::Buffer {
                buffer: id(30),
                offset: 24,
            },
        },
        34 => md::Command::SetRenderArgumentTable {
            stages: 3,
            table: id(60),
        },
        35 => md::Command::SetComputeArgumentTable(Some(id(60))),
        36 => md::Command::SetComputeArgumentTable(None),
        37 => md::Command::SetArgumentTableState {
            table: id(60),
            state: md::ArgumentTableState {
                buffers: vec![
                    (0, md::ArgumentBufferBinding::Cleared),
                    (1, md::ArgumentBufferBinding::Resource { resource: id(30) }),
                    (
                        2,
                        md::ArgumentBufferBinding::Address {
                            buffer: id(30),
                            offset: 16,
                            attribute_stride: Some(32),
                        },
                    ),
                ],
                textures: vec![(0, Some(id(10))), (1, None)],
                samplers: vec![(0, Some(id(40)))],
            },
        },
        38 => md::Command::SetDepthBias {
            depth_bias: 0.5,
            slope_scale: 1.5,
            clamp: 2.5,
        },
        39 => md::Command::SetDepthClipMode(1),
        40 => md::Command::SetStencilReferenceValue(7),
        41 => md::Command::SetStencilFrontBackReferenceValue { front: 1, back: 2 },
        42 => md::Command::SetVisibilityResultMode {
            mode: 1,
            offset: 16,
        },
        43 => md::Command::DrawMeshThreadgroups {
            threadgroups: [1, 2, 3],
            threads_per_object: [4, 5, 6],
            threads_per_mesh: [7, 8, 9],
        },
        44 => md::Command::DrawMeshThreads {
            threads: [1, 2, 3],
            threads_per_object: [4, 5, 6],
            threads_per_mesh: [7, 8, 9],
        },
        45 => md::Command::DrawMeshThreadgroupsIndirect {
            indirect_buffer: id(30),
            indirect_buffer_offset: 8,
            threads_per_object: [4, 5, 6],
            threads_per_mesh: [7, 8, 9],
        },
        46 => md::Command::DispatchThreadsPerTile {
            threads_per_tile: [8, 8, 1],
        },
        47 => md::Command::DispatchThreadsIndirect {
            indirect_buffer: id(30),
            indirect_buffer_offset: 12,
        },
        48 => md::Command::SetThreadgroupMemoryLength {
            length: 256,
            index: 1,
        },
        49 => md::Command::SetRenderAccelerationStructure {
            stage: md::RENDER_STAGE_VERTEX,
            index: 2,
            acceleration_structure: Some(id(21)),
        },
        50 => md::Command::SetRenderVisibleFunctionTable {
            stage: md::RENDER_STAGE_FRAGMENT,
            index: 3,
            table: Some(id(24)),
        },
        51 => md::Command::SetRenderIntersectionFunctionTable {
            stage: md::RENDER_STAGE_TILE,
            index: 4,
            table: Some(id(25)),
        },
        52 => md::Command::SetComputeAccelerationStructure {
            index: 5,
            acceleration_structure: None,
        },
        53 => md::Command::SetComputeVisibleFunctionTable {
            index: 6,
            table: Some(id(24)),
        },
        54 => md::Command::SetComputeIntersectionFunctionTable {
            index: 7,
            table: Some(id(25)),
        },
        55 => md::Command::SetColorAttachmentMap(Some(md::ColorAttachmentMapping {
            physical: [1, 0, 2, 3, 4, 5, 6, 7],
        })),
        56 => md::Command::SetColorAttachmentMap(None),
        57 => md::Command::SetColorStoreAction {
            action: 1,
            index: 3,
        },
        58 => md::Command::SetDepthStoreAction(2),
        59 => md::Command::SetStencilStoreAction(0),
        60 => md::Command::Barrier(md::Barrier {
            kind: md::BARRIER_CONSUMER,
            after_stages: md::BARRIER_KNOWN_STAGES,
            before_stages: md::BARRIER_ALL_STAGES,
            visibility: 3,
        }),
        61 => md::Command::CopyTextureToTexture {
            source: id(10),
            source_slice: 1,
            source_level: 2,
            source_origin: [1, 2, 3],
            source_size: [4, 5, 6],
            destination: id(11),
            destination_slice: 3,
            destination_level: 4,
            destination_origin: [5, 6, 7],
        },
        62 => md::Command::CopyTextureToBuffer {
            source: id(10),
            source_slice: 0,
            source_level: 0,
            source_origin: [0, 0, 0],
            source_size: [4, 4, 1],
            destination: id(31),
            destination_offset: 8,
            destination_bytes_per_row: 16,
            destination_bytes_per_image: 0,
            options: 1,
        },
        63 => md::Command::CopyBufferToTexture {
            source: id(30),
            source_offset: 16,
            source_bytes_per_row: 16,
            source_bytes_per_image: 0,
            source_size: [4, 4, 1],
            destination: id(11),
            destination_slice: 2,
            destination_level: 1,
            destination_origin: [1, 1, 0],
            options: 2,
        },
        64 => md::Command::CopyTextureWhole {
            source: id(10),
            destination: id(11),
        },
        65 => md::Command::CopyTextureSlices {
            source: id(10),
            source_slice: 1,
            source_level: 2,
            destination: id(11),
            destination_slice: 3,
            destination_level: 4,
            slice_count: 5,
            level_count: 6,
        },
        66 => md::Command::GenerateMipmaps { texture: id(11) },
        _ => unreachable!("sample command index out of range"),
    }
}

fn records() -> Vec<md::Record> {
    let commands = (0..67).map(sample_command).collect();
    vec![
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            executable: "probe".to_owned(),
            started_unix_seconds: 123,
            process_id: 456,
        }),
        md::Record::CaptureEnvironment(CaptureEnvironment {
            os: OperatingSystem::MacOs,
            architecture: Architecture::AArch64,
            machine: Some("studio".to_owned()),
            device: None,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 0x1234,
        }),
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "buffer".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 64,
                    options: 0,
                }),
            },
        },
        md::Record::Resource {
            id: id(2),
            created: 1,
            resource: md::ResourceDesc {
                name: "texture".to_owned(),
                kind: md::ResourceKind::Texture(md::TextureDesc {
                    texture_type: 2,
                    pixel_format: 70,
                    width: 4,
                    height: 4,
                    depth: 1,
                    mipmap_level_count: 1,
                    sample_count: 1,
                    array_length: 1,
                    usage: 5,
                    options: 0,
                }),
            },
        },
        md::Record::Library {
            id: id(3),
            library: md::Library {
                source: true,
                data: b"metal source".to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: md::CompileOptions {
                    language_version: Some((3 << 16) | 2),
                    preprocessor_macros: vec![
                        md::PreprocessorMacro {
                            name: "FEATURE".to_owned(),
                            value: md::PreprocessorMacroValue::Number("7".to_owned()),
                        },
                        md::PreprocessorMacro {
                            name: "NAME".to_owned(),
                            value: md::PreprocessorMacroValue::String("value".to_owned()),
                        },
                    ],
                },
            },
        },
        md::Record::Function {
            id: id(4),
            function: md::Function {
                library: id(3),
                name: "main_vertex".to_owned(),
            },
        },
        md::Record::BinaryFunction {
            id: id(20),
            binary: md::BinaryFunction {
                name: "linked".to_owned(),
                function: id(4),
                options: 2,
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(5),
            linking: md::PipelineLinkingDesc::DynamicRender {
                vertex: Some(Box::new(md::StageLinkingDesc {
                    max_call_stack_depth: 3,
                    binary_functions: vec![id(20)],
                    preloaded_libraries: Vec::new(),
                })),
                fragment: None,
                tile: None,
                object: None,
                mesh: None,
                vertex_static: None,
                fragment_static: None,
                tile_static: None,
                object_static: None,
                mesh_static: None,
                support_vertex_binary_linking: true,
                support_fragment_binary_linking: false,
                support_object_binary_linking: false,
                support_mesh_binary_linking: false,
                support_binary_linking: false,
            },
        },
        md::Record::RenderPipeline {
            id: id(5),
            pipeline: md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
                vertex_function: id(4),
                fragment_function: None,
                vertex_descriptor: Some(md::VertexDescriptorDesc {
                    attributes: vec![
                        Some(md::VertexAttributeDesc {
                            format: 31,
                            offset: 0,
                            buffer_index: 0,
                        }),
                        None,
                        Some(md::VertexAttributeDesc {
                            format: 29,
                            offset: 16,
                            buffer_index: 1,
                        }),
                    ],
                    layouts: vec![
                        md::VertexBufferLayoutDesc {
                            stride: 32,
                            step_function: 1,
                            step_rate: 1,
                        },
                        md::VertexBufferLayoutDesc {
                            stride: 16,
                            step_function: 2,
                            step_rate: 2,
                        },
                    ],
                }),
                color_attachments: vec![
                    Some(md::ColorAttachmentDesc {
                        pixel_format: 80,
                        blending_state: 1,
                        source_rgb_blend_factor: 1,
                        destination_rgb_blend_factor: 2,
                        rgb_blend_operation: 0,
                        source_alpha_blend_factor: 3,
                        destination_alpha_blend_factor: 4,
                        alpha_blend_operation: 1,
                        write_mask: 0xf,
                    }),
                    None,
                ],
                depth_attachment_format: Some(252),
                stencil_attachment_format: None,
                sample_count: 1,
                alpha_to_coverage_enabled: false,
                rasterization_enabled: true,
                input_primitive_topology: 1,
                support_indirect_command_buffers: false,
                color_attachment_mapping_state: 0,
                tessellation: None,
            }),
        },
        md::Record::ComputePipeline {
            id: id(6),
            desc: md::ComputePipelineDesc { function: id(4) },
        },
        md::Record::DepthStencilState {
            id: id(7),
            desc: md::DepthStencilDesc {
                depth_compare_function: 1,
                depth_write_enabled: true,
                front: md::StencilDesc {
                    stencil_compare_function: 2,
                    stencil_failure_operation: 1,
                    depth_failure_operation: 2,
                    depth_stencil_pass_operation: 3,
                    read_mask: 0xff,
                    write_mask: 0x7f,
                },
                back: md::StencilDesc {
                    stencil_compare_function: 3,
                    stencil_failure_operation: 2,
                    depth_failure_operation: 1,
                    depth_stencil_pass_operation: 0,
                    read_mask: 0x0f,
                    write_mask: 0xf0,
                },
            },
        },
        md::Record::Sampler {
            id: id(8),
            desc: md::SamplerDesc {
                min_filter: 1,
                mag_filter: 2,
                mip_filter: 1,
                max_anisotropy: 4,
                s_address_mode: 1,
                t_address_mode: 2,
                r_address_mode: 3,
                border_color: 1,
                reduction_mode: 1,
                normalized_coordinates: true,
                lod_min_clamp: 0.0,
                lod_max_clamp: 16.0,
                lod_average: false,
                lod_bias: -0.5,
                compare_function: 2,
                support_argument_buffers: true,
            },
        },
        md::Record::ArgumentTable {
            id: id(60),
            desc: md::ArgumentTableDesc {
                max_buffer_bind_count: 8,
                max_texture_bind_count: 16,
                max_sampler_state_bind_count: 4,
                initialize_bindings: true,
                support_attribute_strides: true,
            },
        },
        md::Record::FunctionHandle {
            id: id(70),
            handle: md::FunctionHandle::RenderPipelineFunction {
                pipeline: id(5),
                function: id(4),
                stage: md::RENDER_STAGE_VERTEX,
            },
        },
        md::Record::FunctionTableState {
            frame: 1,
            table: id(71),
            state: md::FunctionTableState::Intersection {
                functions: [(0, Some(id(70))), (1, None)].into_iter().collect(),
                buffers: [(
                    0,
                    md::FunctionBufferBinding {
                        buffer: Some(id(1)),
                        offset: 4,
                    },
                )]
                .into_iter()
                .collect(),
                visible_function_tables: [(0, Some(id(72)))].into_iter().collect(),
                opaque_triangles: [(0, 1)].into_iter().collect(),
                opaque_curves: [(1, 2)].into_iter().collect(),
            },
        },
        md::Record::TextureViewPool {
            id: id(80),
            desc: md::TextureViewPoolDesc {
                resource_view_count: 4,
            },
        },
        md::Record::TextureView {
            id: id(81),
            desc: md::TextureViewDesc {
                pool: id(80),
                index: 1,
                source: md::TextureViewSource::Texture {
                    texture: id(2),
                    descriptor: Some(md::TextureViewDescriptorDesc {
                        pixel_format: 70,
                        texture_type: 2,
                        level_location: 0,
                        level_length: 1,
                        slice_location: 0,
                        slice_length: 1,
                        swizzle: [0, 1, 2, 3],
                        min_lod_bits: 0.5f32.to_bits(),
                    }),
                },
            },
        },
        md::Record::TextureView {
            id: id(82),
            desc: md::TextureViewDesc {
                pool: id(80),
                index: 2,
                source: md::TextureViewSource::Buffer {
                    buffer: id(1),
                    descriptor: md::TextureDesc {
                        texture_type: 2,
                        pixel_format: 70,
                        width: 2,
                        height: 2,
                        depth: 1,
                        mipmap_level_count: 1,
                        sample_count: 1,
                        array_length: 1,
                        usage: 1,
                        options: 0,
                    },
                    offset: 0,
                    bytes_per_row: 8,
                },
            },
        },
        md::Record::ResidencySet {
            id: id(83),
            desc: md::ResidencySetDesc {
                initial_capacity: 4,
            },
        },
        md::Record::ResidencySetState {
            set: id(83),
            state: md::ResidencySetState {
                resources: vec![id(1), id(2)],
                committed: true,
                requested: true,
            },
        },
        md::Record::ResidencySetQueueBinding {
            set: id(83),
            attached: true,
        },
        md::Record::FrameBegin(1),
        md::Record::Commands { frame: 1, commands },
        md::Record::IndirectCommands {
            frame: 1,
            buffer: id(9),
            slots: vec![
                vec![
                    md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                        Some(id(5)),
                    )),
                    md::IndirectCommand::Render(md::IndirectRenderCommand::SetVertexBuffer {
                        index: 0,
                        resource: Some(id(1)),
                        offset: 8,
                    }),
                    md::IndirectCommand::Render(md::IndirectRenderCommand::DrawPrimitives(
                        md::DrawArguments {
                            primitive_type: 3,
                            vertex_start: 0,
                            vertex_count: 3,
                            instance_count: 1,
                            base_instance: 0,
                        },
                    )),
                    md::IndirectCommand::Render(md::IndirectRenderCommand::SetBarrier),
                ],
                vec![md::IndirectCommand::Compute(
                    md::IndirectComputeCommand::DispatchThreadgroups {
                        groups: [1, 2, 3],
                        threads_per_threadgroup: [4, 5, 6],
                    },
                )],
            ],
        },
        md::Record::Present {
            frame: 1,
            texture: id(2),
        },
        md::Record::GpuTiming {
            frame: 1,
            timing: md::GpuTiming {
                first_event: 1,
                last_event: 10,
                start_nanoseconds: 1_000,
                end_nanoseconds: 2_500,
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(2),
            data: vec![1, 2, 3, 4],
        },
        md::Record::Blocker("blocked".to_owned()),
        md::Record::Warning("warned".to_owned()),
    ]
}

#[test]
fn metal_records_round_trip_with_all_commands() {
    for record in records() {
        let payload = record.encode().unwrap();
        let decoded = md::Record::decode(record.chunk_id(), &payload).unwrap();
        assert_eq!(decoded, record);
    }
}

#[test]
fn metal_chunk_ids_are_registered() {
    for record in records() {
        assert!(ids::KNOWN.contains(&record.chunk_id()));
    }
}

#[test]
fn metal_function_handles_and_tables_round_trip() {
    let handles = vec![
        md::FunctionHandle::Function { function: id(1) },
        md::FunctionHandle::BinaryFunction { binary: id(2) },
        md::FunctionHandle::ComputePipelineName {
            pipeline: id(3),
            name: "kernel".to_owned(),
        },
        md::FunctionHandle::ComputePipelineFunction {
            pipeline: id(3),
            function: id(4),
        },
        md::FunctionHandle::ComputePipelineBinary {
            pipeline: id(3),
            binary: id(2),
        },
        md::FunctionHandle::RenderPipelineName {
            pipeline: id(5),
            name: "vertex".to_owned(),
            stage: md::RENDER_STAGE_VERTEX,
        },
        md::FunctionHandle::RenderPipelineFunction {
            pipeline: id(5),
            function: id(4),
            stage: md::RENDER_STAGE_MESH,
        },
        md::FunctionHandle::RenderPipelineBinary {
            pipeline: id(5),
            binary: id(2),
            stage: md::RENDER_STAGE_OBJECT,
        },
    ];
    for (index, handle) in handles.into_iter().enumerate() {
        let record = md::Record::FunctionHandle {
            id: id(index as u32 + 100),
            handle,
        };
        let payload = record.encode().unwrap();
        assert_eq!(
            md::Record::decode(record.chunk_id(), &payload).unwrap(),
            record
        );
    }
    let states = [
        md::FunctionTableState::Visible {
            functions: [(2, Some(id(1))), (3, None)].into_iter().collect(),
        },
        md::FunctionTableState::Intersection {
            functions: [(2, Some(id(1)))].into_iter().collect(),
            buffers: [(
                4,
                md::FunctionBufferBinding {
                    buffer: None,
                    offset: 16,
                },
            )]
            .into_iter()
            .collect(),
            visible_function_tables: [(5, None)].into_iter().collect(),
            opaque_triangles: [(2, 3)].into_iter().collect(),
            opaque_curves: [(4, 5)].into_iter().collect(),
        },
    ];
    for (index, state) in states.into_iter().enumerate() {
        let record = md::Record::FunctionTableState {
            frame: 1,
            table: id(index as u32 + 200),
            state,
        };
        let payload = record.encode().unwrap();
        assert_eq!(
            md::Record::decode(record.chunk_id(), &payload).unwrap(),
            record
        );
    }
}

#[test]
fn metal_record_rejects_unknown_tags() {
    let payload = vec![250];
    let error = md::Command::decode(&mut lampas_core::binary::Reader::new(&payload)).unwrap_err();
    assert!(matches!(error, lampas_model::Error::UnknownTag { .. }));
}

#[test]
fn metal_records_round_trip_every_indirect_command_variant() {
    let render = vec![
        md::IndirectRenderCommand::SetRenderPipelineState(Some(id(1))),
        md::IndirectRenderCommand::SetVertexBuffer {
            index: 0,
            resource: Some(id(2)),
            offset: 4,
        },
        md::IndirectRenderCommand::SetFragmentBuffer {
            index: 1,
            resource: None,
            offset: 8,
        },
        md::IndirectRenderCommand::SetObjectBuffer {
            index: 2,
            resource: Some(id(3)),
            offset: 12,
        },
        md::IndirectRenderCommand::SetMeshBuffer {
            index: 3,
            resource: Some(id(4)),
            offset: 16,
        },
        md::IndirectRenderCommand::SetObjectThreadgroupMemoryLength {
            length: 64,
            index: 1,
        },
        md::IndirectRenderCommand::DrawPrimitives(md::DrawArguments {
            primitive_type: 3,
            vertex_start: 1,
            vertex_count: 4,
            instance_count: 2,
            base_instance: 1,
        }),
        md::IndirectRenderCommand::DrawIndexedPrimitives(md::DrawIndexedArguments {
            primitive_type: 3,
            index_count: 6,
            index_type: 1,
            index_buffer: Some(id(5)),
            index_buffer_offset: 4,
            instance_count: 1,
            base_vertex: -1,
            base_instance: 2,
        }),
        md::IndirectRenderCommand::SetVertexBufferStride {
            index: 4,
            resource: Some(id(8)),
            offset: 20,
            attribute_stride: 32,
        },
        md::IndirectRenderCommand::DrawPatches(md::PatchDrawArguments {
            control_points: 3,
            patch_start: 1,
            patch_count: 2,
            patch_index_buffer: Some(id(9)),
            patch_index_buffer_offset: 4,
            instance_count: 1,
            base_instance: 2,
            tessellation_factor_buffer: id(10),
            tessellation_factor_buffer_offset: 8,
            tessellation_factor_buffer_instance_stride: 16,
        }),
        md::IndirectRenderCommand::DrawIndexedPatches(md::IndexedPatchDrawArguments {
            control_points: 4,
            patch_start: 2,
            patch_count: 3,
            patch_index_buffer: None,
            patch_index_buffer_offset: 0,
            control_point_index_buffer: id(11),
            control_point_index_buffer_offset: 12,
            instance_count: 2,
            base_instance: 3,
            tessellation_factor_buffer: id(10),
            tessellation_factor_buffer_offset: 24,
            tessellation_factor_buffer_instance_stride: 32,
        }),
        md::IndirectRenderCommand::DrawMeshThreadgroups {
            threadgroups: [1, 2, 3],
            threads_per_object: [4, 5, 6],
            threads_per_mesh: [7, 8, 9],
        },
        md::IndirectRenderCommand::DrawMeshThreads {
            threads: [10, 11, 12],
            threads_per_object: [13, 14, 15],
            threads_per_mesh: [16, 17, 18],
        },
        md::IndirectRenderCommand::SetBarrier,
        md::IndirectRenderCommand::ClearBarrier,
        md::IndirectRenderCommand::SetDepthStencilState(Some(id(6))),
        md::IndirectRenderCommand::SetDepthBias {
            depth_bias: 0.5,
            slope_scale: 1.5,
            clamp: 2.0,
        },
        md::IndirectRenderCommand::SetDepthClipMode(1),
        md::IndirectRenderCommand::SetCullMode(2),
        md::IndirectRenderCommand::SetFrontFacingWinding(1),
        md::IndirectRenderCommand::SetTriangleFillMode(1),
        md::IndirectRenderCommand::Reset,
    ];
    let compute = vec![
        md::IndirectComputeCommand::SetComputePipelineState(Some(id(7))),
        md::IndirectComputeCommand::SetKernelBuffer {
            index: 0,
            resource: Some(id(2)),
            offset: 16,
        },
        md::IndirectComputeCommand::SetThreadgroupMemoryLength {
            length: 128,
            index: 2,
        },
        md::IndirectComputeCommand::DispatchThreadgroups {
            groups: [1, 2, 3],
            threads_per_threadgroup: [4, 5, 6],
        },
        md::IndirectComputeCommand::DispatchThreads {
            threads: [8, 9, 10],
            threads_per_threadgroup: [4, 5, 6],
        },
        md::IndirectComputeCommand::SetKernelBufferStride {
            index: 3,
            resource: Some(id(12)),
            offset: 24,
            attribute_stride: 48,
        },
        md::IndirectComputeCommand::SetStageInRegion {
            origin: [1, 2, 3],
            size: [4, 5, 6],
        },
        md::IndirectComputeCommand::SetBarrier,
        md::IndirectComputeCommand::ClearBarrier,
        md::IndirectComputeCommand::SetImageblockWidthHeight {
            width: 16,
            height: 32,
        },
        md::IndirectComputeCommand::Reset,
    ];
    let slots = vec![
        render
            .into_iter()
            .map(md::IndirectCommand::Render)
            .collect(),
        compute
            .into_iter()
            .map(md::IndirectCommand::Compute)
            .collect(),
    ];
    let record = md::Record::IndirectCommands {
        frame: 1,
        buffer: id(9),
        slots,
    };
    let payload = record.encode().unwrap();
    let decoded = md::Record::decode(record.chunk_id(), &payload).unwrap();
    assert_eq!(decoded, record);
    let desc = md::IndirectCommandBufferDesc {
        command_types: md::INDIRECT_COMMAND_CONCURRENT_DISPATCH,
        inherit_pipeline_state: true,
        inherit_buffers: false,
        inherit_depth_stencil_state: true,
        inherit_depth_bias: false,
        inherit_depth_clip_mode: true,
        inherit_cull_mode: false,
        inherit_front_facing_winding: true,
        inherit_triangle_fill_mode: false,
        max_command_count: 8,
        max_vertex_buffer_bind_count: 4,
        max_fragment_buffer_bind_count: 3,
        max_kernel_buffer_bind_count: 2,
        max_kernel_threadgroup_memory_bind_count: 1,
        max_object_buffer_bind_count: 4,
        max_mesh_buffer_bind_count: 5,
        max_object_threadgroup_memory_bind_count: 1,
        support_ray_tracing: false,
        support_dynamic_attribute_stride: true,
        support_color_attachment_mapping: false,
        options: 0,
    };
    assert!(desc.compute());
    let resource = md::Record::Resource {
        id: id(9),
        created: 1,
        resource: md::ResourceDesc {
            name: "icb".to_owned(),
            kind: md::ResourceKind::IndirectCommandBuffer(desc),
        },
    };
    let payload = resource.encode().unwrap();
    assert_eq!(
        md::Record::decode(ids::METAL_RESOURCE, &payload).unwrap(),
        resource
    );
    let named = md::Record::ObjectNamed {
        id: id(9),
        name: "icb".to_owned(),
    };
    let payload = named.encode().unwrap();
    assert_eq!(
        md::Record::decode(ids::OBJECT_NAMED, &payload).unwrap(),
        named
    );
}

#[test]
fn metal_acceleration_structure_records_round_trip() {
    let primitive = md::AccelerationStructureDescriptor::Primitive(md::PrimitiveDescriptor {
        usage: 1,
        motion_start_border_mode: 0,
        motion_end_border_mode: 0,
        motion_start_time_bits: 0.0f32.to_bits(),
        motion_end_time_bits: 1.0f32.to_bits(),
        motion_keyframe_count: 1,
        geometries: vec![
            md::GeometryDescriptor {
                intersection_function_table_offset: 3,
                opaque: true,
                allow_duplicate_intersection_function_invocation: false,
                primitive_data_buffer: Some(md::BufferSlice {
                    buffer: id(7),
                    offset: 16,
                }),
                primitive_data_stride: 8,
                primitive_data_element_size: 4,
                geometry: md::GeometryKind::Triangles(md::TriangleGeometry {
                    vertex_buffers: vec![md::BufferSlice {
                        buffer: id(1),
                        offset: 0,
                    }],
                    vertex_stride: 12,
                    vertex_format: md::acceleration::VERTEX_FORMAT_FLOAT3,
                    index_buffer: Some(md::BufferSlice {
                        buffer: id(2),
                        offset: 4,
                    }),
                    index_type: md::acceleration::INDEX_TYPE_UINT16,
                    triangle_count: 3,
                    transformation_matrix: Some(md::BufferSlice {
                        buffer: id(3),
                        offset: 8,
                    }),
                    transformation_matrix_layout: md::acceleration::MATRIX_LAYOUT_COLUMN_MAJOR,
                }),
            },
            md::GeometryDescriptor {
                intersection_function_table_offset: 0,
                opaque: false,
                allow_duplicate_intersection_function_invocation: true,
                primitive_data_buffer: None,
                primitive_data_stride: 0,
                primitive_data_element_size: 0,
                geometry: md::GeometryKind::BoundingBoxes(md::BoundingBoxGeometry {
                    bounding_box_buffers: vec![md::BufferSlice {
                        buffer: id(4),
                        offset: 0,
                    }],
                    stride: 24,
                    count: 2,
                }),
            },
        ],
    });
    let instance = md::AccelerationStructureDescriptor::Instance(md::InstanceDescriptor {
        usage: 0,
        form: md::InstanceDescriptorForm::Instance,
        instance_descriptor_type: md::acceleration::INSTANCE_DESCRIPTOR_USER_ID,
        instance_descriptor_buffer: Some(md::BufferSlice {
            buffer: id(5),
            offset: 64,
        }),
        instance_descriptor_stride: 68,
        count: md::InstanceCount::Direct { count: 2 },
        instanced_acceleration_structures: vec![id(8)],
        resource_structures: Default::default(),
        motion_transforms: None,
        transformation_matrix_layout: md::acceleration::MATRIX_LAYOUT_ROW_MAJOR,
    });
    let resource = md::Record::Resource {
        id: id(8),
        created: 1,
        resource: md::ResourceDesc {
            name: "acceleration".to_owned(),
            kind: md::ResourceKind::AccelerationStructure(md::AccelerationStructureDesc {
                size: 4096,
                descriptor: Some(primitive.clone()),
            }),
        },
    };
    let payload = resource.encode().unwrap();
    assert_eq!(
        md::Record::decode(ids::METAL_RESOURCE, &payload).unwrap(),
        resource
    );
    let commands = vec![
        md::Command::BeginAccelerationStructure,
        md::Command::BuildAccelerationStructure {
            destination: id(8),
            descriptor: primitive,
            scratch_buffer: id(6),
            scratch_offset: 16,
        },
        md::Command::RefitAccelerationStructure {
            source: id(8),
            descriptor: instance.clone(),
            destination: None,
            scratch_buffer: Some(id(6)),
            scratch_offset: 32,
            options: Some(3),
        },
        md::Command::CopyAccelerationStructure {
            source: id(8),
            destination: id(9),
        },
        md::Command::CopyAndCompactAccelerationStructure {
            source: id(8),
            destination: id(9),
        },
        md::Command::WriteCompactedAccelerationStructureSize {
            acceleration_structure: id(8),
            buffer: id(6),
            offset: 64,
            size_data_type: Some(85),
        },
        md::Command::EndEncoding,
    ];
    for command in commands {
        let mut writer = lampas_core::binary::Writer::new();
        command.encode(&mut writer).unwrap();
        let payload = writer.finish();
        let mut reader = lampas_core::binary::Reader::new(&payload);
        assert_eq!(md::Command::decode(&mut reader).unwrap(), command);
        reader.finish().unwrap();
    }
    let record = md::Record::Resource {
        id: id(9),
        created: 2,
        resource: md::ResourceDesc {
            name: String::new(),
            kind: md::ResourceKind::AccelerationStructure(md::AccelerationStructureDesc {
                size: 2048,
                descriptor: Some(instance),
            }),
        },
    };
    let payload = record.encode().unwrap();
    assert_eq!(
        md::Record::decode(ids::METAL_RESOURCE, &payload).unwrap(),
        record
    );
}

#[test]
fn metal_motion_and_indirect_acceleration_descriptors_round_trip() {
    let primitive = md::AccelerationStructureDescriptor::Primitive(md::PrimitiveDescriptor {
        usage: 3,
        motion_start_border_mode: 0,
        motion_end_border_mode: 1,
        motion_start_time_bits: 0.25f32.to_bits(),
        motion_end_time_bits: 0.75f32.to_bits(),
        motion_keyframe_count: 2,
        geometries: vec![
            md::GeometryDescriptor {
                intersection_function_table_offset: 0,
                opaque: true,
                allow_duplicate_intersection_function_invocation: true,
                primitive_data_buffer: None,
                primitive_data_stride: 0,
                primitive_data_element_size: 0,
                geometry: md::GeometryKind::Triangles(md::TriangleGeometry {
                    vertex_buffers: vec![
                        md::BufferSlice {
                            buffer: id(1),
                            offset: 0,
                        },
                        md::BufferSlice {
                            buffer: id(2),
                            offset: 12,
                        },
                    ],
                    vertex_stride: 12,
                    vertex_format: md::acceleration::VERTEX_FORMAT_FLOAT3,
                    index_buffer: Some(md::BufferSlice {
                        buffer: id(3),
                        offset: 4,
                    }),
                    index_type: md::acceleration::INDEX_TYPE_UINT16,
                    triangle_count: 4,
                    transformation_matrix: None,
                    transformation_matrix_layout: md::acceleration::MATRIX_LAYOUT_COLUMN_MAJOR,
                }),
            },
            md::GeometryDescriptor {
                intersection_function_table_offset: 0,
                opaque: false,
                allow_duplicate_intersection_function_invocation: false,
                primitive_data_buffer: None,
                primitive_data_stride: 0,
                primitive_data_element_size: 0,
                geometry: md::GeometryKind::BoundingBoxes(md::BoundingBoxGeometry {
                    bounding_box_buffers: vec![
                        md::BufferSlice {
                            buffer: id(4),
                            offset: 0,
                        },
                        md::BufferSlice {
                            buffer: id(5),
                            offset: 24,
                        },
                    ],
                    stride: 24,
                    count: 2,
                }),
            },
        ],
    });
    let instance = md::AccelerationStructureDescriptor::Instance(md::InstanceDescriptor {
        usage: 1,
        form: md::InstanceDescriptorForm::IndirectInstance,
        instance_descriptor_type: md::acceleration::INSTANCE_DESCRIPTOR_INDIRECT_MOTION,
        instance_descriptor_buffer: Some(md::BufferSlice {
            buffer: id(6),
            offset: 64,
        }),
        instance_descriptor_stride: 48,
        count: md::InstanceCount::Indirect {
            max_count: 4,
            buffer: Some(md::BufferSlice {
                buffer: id(7),
                offset: 8,
            }),
        },
        instanced_acceleration_structures: Vec::new(),
        resource_structures: [
            (0x1234_5678_9abc_def0u64, id(8)),
            (0x0fed_cba9_8765_4321u64, id(9)),
        ]
        .into_iter()
        .collect(),
        motion_transforms: Some(md::MotionTransformDescriptor {
            buffer: Some(md::BufferSlice {
                buffer: id(10),
                offset: 48,
            }),
            count: 6,
            transform_type: md::acceleration::MOTION_TRANSFORM_COMPONENT,
            stride: 64,
            count_buffer: Some(md::BufferSlice {
                buffer: id(11),
                offset: 0,
            }),
        }),
        transformation_matrix_layout: md::acceleration::MATRIX_LAYOUT_ROW_MAJOR,
    });
    for descriptor in [primitive, instance] {
        let mut writer = lampas_core::binary::Writer::new();
        descriptor.encode(&mut writer).unwrap();
        let payload = writer.finish();
        let mut reader = lampas_core::binary::Reader::new(&payload);
        assert_eq!(
            md::AccelerationStructureDescriptor::decode(&mut reader).unwrap(),
            descriptor
        );
        reader.finish().unwrap();
    }
}

#[test]
fn metal_vertex_descriptor_tolerates_sparse_attributes() {
    let descriptor = md::VertexDescriptorDesc {
        attributes: vec![None, None],
        layouts: vec![md::VertexBufferLayoutDesc::DEFAULT],
    };
    let mut writer = lampas_core::binary::Writer::new();
    descriptor.encode(&mut writer).unwrap();
    let payload = writer.finish();
    let mut reader = lampas_core::binary::Reader::new(&payload);
    let decoded = md::VertexDescriptorDesc::decode(&mut reader).unwrap();
    assert_eq!(decoded, descriptor);
    reader.finish().unwrap();
}

#[test]
fn metal_pipeline_linking_variants_round_trip() {
    let records = vec![
        md::Record::BinaryFunction {
            id: id(20),
            binary: md::BinaryFunction {
                name: "binary".to_owned(),
                function: id(40),
                options: 3,
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(30),
            linking: md::PipelineLinkingDesc::DynamicCompute {
                stage: Some(Box::new(md::StageLinkingDesc {
                    max_call_stack_depth: 2,
                    binary_functions: vec![id(20), id(21)],
                    preloaded_libraries: Vec::new(),
                })),
                static_linking: None,
                support_binary_linking: true,
                thread_group_size_is_multiple_of_thread_execution_width: false,
                max_total_threads_per_threadgroup: 0,
                required_threads_per_threadgroup: [0, 0, 0],
                support_indirect_command_buffers: false,
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(31),
            linking: md::PipelineLinkingDesc::DerivedRender {
                base: id(30),
                vertex: vec![id(20)],
                fragment: vec![id(21)],
                tile: Vec::new(),
                object: vec![id(22)],
                mesh: vec![id(23)],
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(32),
            linking: md::PipelineLinkingDesc::DerivedCompute {
                base: id(33),
                binary_functions: vec![id(20), id(21)],
            },
        },
    ];
    for record in records {
        let payload = record.encode().unwrap();
        assert_eq!(
            md::Record::decode(record.chunk_id(), &payload).unwrap(),
            record
        );
        assert!(ids::KNOWN.contains(&record.chunk_id()));
    }
}

#[test]
fn metal_linked_function_pipeline_variants_round_trip() {
    let set = md::LinkedFunctionSet {
        functions: vec![id(4), id(5)],
        binary_functions: vec![id(6)],
        private_functions: vec![id(7)],
        groups: vec![md::FunctionGroup {
            name: "hit".to_owned(),
            functions: vec![id(8), id(9)],
        }],
    };
    let records = vec![
        md::Record::FunctionDescriptor {
            id: id(50),
            descriptor: md::FunctionDescriptor::Legacy {
                name: "intersect".to_owned(),
                specialized_name: Some("intersect_spec".to_owned()),
                options: 3,
                constants: vec![
                    md::FunctionConstant {
                        location: md::FunctionConstantLocation::Index(1),
                        data_type: 3,
                        data: 1.5f32.to_le_bytes().to_vec(),
                    },
                    md::FunctionConstant {
                        location: md::FunctionConstantLocation::Name("flag".to_owned()),
                        data_type: 53,
                        data: vec![1, 0, 1, 0],
                    },
                ],
                intersection: true,
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(60),
            linking: md::PipelineLinkingDesc::LinkedRender {
                vertex: Some(Box::new(set.clone())),
                fragment: None,
                tile: None,
                object: None,
                mesh: None,
                support_adding_vertex_binary_functions: true,
                support_adding_fragment_binary_functions: false,
                support_adding_binary_functions: false,
                max_call_stack_depth: 0,
                preloaded_libraries: Vec::new(),
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(61),
            linking: md::PipelineLinkingDesc::LinkedCompute {
                thread_group_size_is_multiple_of_thread_execution_width: true,
                max_total_threads_per_threadgroup: 1024,
                required_threads_per_threadgroup: [32, 32, 1],
                support_indirect_command_buffers: true,
                support_adding_binary_functions: true,
                max_call_stack_depth: 8,
                linked: Some(Box::new(set)),
                preloaded_libraries: vec![id(70)],
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(62),
            linking: md::PipelineLinkingDesc::BinaryCompute {
                base: id(60),
                functions: vec![id(4), id(5)],
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(63),
            linking: md::PipelineLinkingDesc::BinaryRender {
                base: id(61),
                vertex: vec![id(4)],
                fragment: vec![id(5)],
                tile: vec![id(6)],
            },
        },
    ];
    for record in records {
        let payload = record.encode().unwrap();
        assert_eq!(
            md::Record::decode(record.chunk_id(), &payload).unwrap(),
            record
        );
        assert!(ids::KNOWN.contains(&record.chunk_id()));
    }
}

#[test]
fn metal_mesh_and_tile_pipelines_and_stage_bindings_round_trip() {
    let mesh = md::Record::RenderPipeline {
        id: id(70),
        pipeline: md::RenderPipelineDesc::Mesh(md::MeshPipelineDesc {
            object_function: Some(id(4)),
            mesh_function: Some(id(4)),
            fragment_function: None,
            color_attachments: vec![
                Some(md::ColorAttachmentDesc {
                    pixel_format: 80,
                    blending_state: 1,
                    source_rgb_blend_factor: 1,
                    destination_rgb_blend_factor: 2,
                    rgb_blend_operation: 1,
                    source_alpha_blend_factor: 3,
                    destination_alpha_blend_factor: 4,
                    alpha_blend_operation: 2,
                    write_mask: 0xf,
                }),
                None,
            ],
            depth_attachment_format: Some(252),
            stencil_attachment_format: Some(253),
            sample_count: 4,
            alpha_to_coverage_enabled: true,
            alpha_to_one_enabled: true,
            rasterization_enabled: false,
            support_indirect_command_buffers: true,
            color_attachment_mapping_state: 0,
            payload_memory_length: 1024,
            max_total_threads_per_object_threadgroup: 32,
            max_total_threads_per_mesh_threadgroup: 64,
            max_total_threadgroups_per_mesh_grid: 128,
            object_threadgroup_size_is_multiple_of_thread_execution_width: true,
            mesh_threadgroup_size_is_multiple_of_thread_execution_width: false,
            required_threads_per_object_threadgroup: [8, 4, 1],
            required_threads_per_mesh_threadgroup: [16, 8, 1],
        }),
    };
    let tile = md::Record::RenderPipeline {
        id: id(71),
        pipeline: md::RenderPipelineDesc::Tile(md::TilePipelineDesc {
            tile_function: id(4),
            color_attachments: vec![Some(80), None, Some(90)],
            sample_count: 2,
            threadgroup_size_matches_tile_size: true,
            max_total_threads_per_threadgroup: 256,
            required_threads_per_threadgroup: [32, 32, 1],
        }),
    };
    for record in [mesh, tile] {
        let payload = record.encode().unwrap();
        assert_eq!(
            md::Record::decode(record.chunk_id(), &payload).unwrap(),
            record
        );
    }
    let commands = vec![
        md::Command::SetObjectBuffer {
            index: 1,
            resource: Some(id(30)),
            offset: 4,
        },
        md::Command::SetMeshBuffer {
            index: 2,
            resource: None,
            offset: 8,
        },
        md::Command::SetTileBuffer {
            index: 3,
            resource: Some(id(31)),
            offset: 12,
        },
        md::Command::SetObjectBytes {
            index: 4,
            data: vec![1, 2, 3],
        },
        md::Command::SetMeshBytes {
            index: 5,
            data: vec![4, 5],
        },
        md::Command::SetTileBytes {
            index: 6,
            data: vec![6],
        },
        md::Command::SetObjectTexture {
            index: 1,
            texture: Some(id(10)),
        },
        md::Command::SetMeshTexture {
            index: 2,
            texture: None,
        },
        md::Command::SetTileTexture {
            index: 3,
            texture: Some(id(11)),
        },
        md::Command::SetObjectSampler {
            index: 1,
            sampler: Some(id(40)),
        },
        md::Command::SetMeshSampler {
            index: 2,
            sampler: None,
        },
        md::Command::SetTileSampler {
            index: 3,
            sampler: Some(id(41)),
        },
        md::Command::SetObjectThreadgroupMemoryLength {
            length: 128,
            index: 2,
        },
        md::Command::SetRenderThreadgroupMemoryLength {
            length: 256,
            offset: 16,
            index: 3,
        },
        md::Command::DrawPatches(md::PatchDrawArguments {
            control_points: 4,
            patch_start: 1,
            patch_count: 2,
            patch_index_buffer: Some(id(30)),
            patch_index_buffer_offset: 8,
            instance_count: 1,
            base_instance: 0,
            tessellation_factor_buffer: id(31),
            tessellation_factor_buffer_offset: 4,
            tessellation_factor_buffer_instance_stride: 64,
        }),
        md::Command::DrawIndexedPatches(md::IndexedPatchDrawArguments {
            control_points: 3,
            patch_start: 0,
            patch_count: 1,
            patch_index_buffer: None,
            patch_index_buffer_offset: 0,
            control_point_index_buffer: id(32),
            control_point_index_buffer_offset: 16,
            instance_count: 2,
            base_instance: 1,
            tessellation_factor_buffer: id(31),
            tessellation_factor_buffer_offset: 0,
            tessellation_factor_buffer_instance_stride: 32,
        }),
        md::Command::SetTessellationFactorScale(0.5),
        md::Command::PushDebugGroup {
            label: "Shadow pass".to_owned(),
        },
        md::Command::PopDebugGroup,
    ];
    for command in commands {
        let mut writer = lampas_core::binary::Writer::new();
        command.encode(&mut writer).unwrap();
        let payload = writer.finish();
        let mut reader = lampas_core::binary::Reader::new(&payload);
        assert_eq!(md::Command::decode(&mut reader).unwrap(), command);
        reader.finish().unwrap();
    }
}

#[test]
fn metal_dynamic_libraries_and_pipeline_specialization_round_trip() {
    let records = vec![
        md::Record::Library {
            id: id(10),
            library: md::Library {
                source: true,
                data: b"helper source".to_vec(),
                library_type: md::LIBRARY_TYPE_DYNAMIC,
                install_name: Some("libhelper.dylib".to_owned()),
                dynamic_libraries: vec![id(20)],
                compile_options: Default::default(),
            },
        },
        md::Record::DynamicLibrary {
            id: id(11),
            library: md::DynamicLibrary {
                install_name: "libhelper.dylib".to_owned(),
                source: md::DynamicLibrarySource::Library(id(10)),
            },
        },
        md::Record::DynamicLibrary {
            id: id(12),
            library: md::DynamicLibrary {
                install_name: "libbinary.dylib".to_owned(),
                source: md::DynamicLibrarySource::Binary(vec![1, 2, 3]),
            },
        },
        md::Record::PipelineSpecialization {
            pipeline: id(30),
            specialization: md::RenderPipelineSpecialization {
                base: id(31),
                color_attachments: vec![
                    Some(md::ColorAttachmentSpecialization {
                        pixel_format: Some(80),
                        blending_state: Some(md::BLEND_STATE_ENABLED),
                        source_rgb_blend_factor: Some(1),
                        destination_rgb_blend_factor: Some(0),
                        rgb_blend_operation: Some(0),
                        source_alpha_blend_factor: Some(1),
                        destination_alpha_blend_factor: Some(0),
                        alpha_blend_operation: Some(0),
                        write_mask: Some(0xf),
                    }),
                    None,
                ],
            },
        },
    ];
    for record in records {
        let payload = record.encode().unwrap();
        assert_eq!(
            md::Record::decode(record.chunk_id(), &payload).unwrap(),
            record
        );
        assert!(ids::KNOWN.contains(&record.chunk_id()));
    }
    let mut base = md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
        vertex_function: id(1),
        fragment_function: None,
        vertex_descriptor: None,
        color_attachments: vec![Some(md::ColorAttachmentDesc {
            pixel_format: md::PIXEL_FORMAT_UNSPECIALIZED,
            blending_state: md::BLEND_STATE_UNSPECIALIZED,
            source_rgb_blend_factor: md::BLEND_FACTOR_UNSPECIALIZED,
            destination_rgb_blend_factor: md::BLEND_FACTOR_UNSPECIALIZED,
            rgb_blend_operation: md::BLEND_OPERATION_UNSPECIALIZED,
            source_alpha_blend_factor: md::BLEND_FACTOR_UNSPECIALIZED,
            destination_alpha_blend_factor: md::BLEND_FACTOR_UNSPECIALIZED,
            alpha_blend_operation: md::BLEND_OPERATION_UNSPECIALIZED,
            write_mask: md::WRITE_MASK_UNSPECIALIZED,
        })],
        depth_attachment_format: None,
        stencil_attachment_format: None,
        sample_count: 1,
        alpha_to_coverage_enabled: false,
        rasterization_enabled: true,
        input_primitive_topology: 0,
        support_indirect_command_buffers: false,
        color_attachment_mapping_state: 0,
        tessellation: None,
    });
    base.apply_specialization(&md::RenderPipelineSpecialization {
        base: id(31),
        color_attachments: vec![Some(md::ColorAttachmentSpecialization {
            pixel_format: Some(80),
            blending_state: Some(md::BLEND_STATE_ENABLED),
            source_rgb_blend_factor: None,
            destination_rgb_blend_factor: None,
            rgb_blend_operation: None,
            source_alpha_blend_factor: None,
            destination_alpha_blend_factor: None,
            alpha_blend_operation: None,
            write_mask: Some(0xf),
        })],
    });
    let md::RenderPipelineDesc::Vertex(base) = base else {
        unreachable!("base is a vertex pipeline")
    };
    let attachment = base.color_attachments[0].unwrap();
    assert_eq!(attachment.pixel_format, 80);
    assert_eq!(attachment.blending_state, md::BLEND_STATE_ENABLED);
    assert_eq!(attachment.write_mask, 0xf);
    assert_eq!(
        attachment.source_rgb_blend_factor,
        md::BLEND_FACTOR_UNSPECIALIZED
    );
}

#[test]
fn metal_function_descriptors_and_static_linking_round_trip() {
    assert_eq!(md::function_constant_data_size(3), Some(4));
    assert_eq!(md::function_constant_data_size(5), Some(16));
    assert_eq!(md::function_constant_data_size(8), Some(32));
    assert_eq!(md::function_constant_data_size(11), Some(48));
    assert_eq!(md::function_constant_data_size(15), Some(64));
    assert_eq!(md::function_constant_data_size(18), Some(8));
    assert_eq!(md::function_constant_data_size(22), Some(16));
    assert_eq!(md::function_constant_data_size(40), Some(8));
    assert_eq!(md::function_constant_data_size(88), Some(32));
    assert_eq!(md::function_constant_data_size(1), None);
    let records = vec![
        md::Record::FunctionDescriptor {
            id: id(50),
            descriptor: md::FunctionDescriptor::Specialized {
                base: id(4),
                name: Some("specialized".to_owned()),
                constants: vec![
                    md::FunctionConstant {
                        location: md::FunctionConstantLocation::Index(2),
                        data_type: 6,
                        data: vec![1; 16],
                    },
                    md::FunctionConstant {
                        location: md::FunctionConstantLocation::Name("count".to_owned()),
                        data_type: 29,
                        data: vec![2; 4],
                    },
                ],
            },
        },
        md::Record::FunctionDescriptor {
            id: id(51),
            descriptor: md::FunctionDescriptor::Stitched {
                functions: vec![id(4), id(50)],
                graph: md::FunctionGraph {
                    function_name: "stitched".to_owned(),
                    nodes: vec![
                        md::FunctionNode {
                            name: "helper".to_owned(),
                            arguments: vec![md::FunctionNodeArgument::Input(0)],
                            control_dependencies: Vec::new(),
                        },
                        md::FunctionNode {
                            name: "output".to_owned(),
                            arguments: vec![md::FunctionNodeArgument::Node(0)],
                            control_dependencies: vec![0],
                        },
                    ],
                    output_node: Some(1),
                    attributes: vec![md::FunctionAttribute::AlwaysInline],
                },
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(30),
            linking: md::PipelineLinkingDesc::DynamicRender {
                vertex: None,
                fragment: None,
                tile: None,
                object: None,
                mesh: None,
                vertex_static: Some(Box::new(md::StageStaticLinking {
                    function_descriptors: vec![id(50)],
                    private_function_descriptors: vec![id(4)],
                    groups: vec![md::FunctionGroup {
                        name: "group".to_owned(),
                        functions: vec![id(50), id(51)],
                    }],
                })),
                fragment_static: None,
                tile_static: None,
                object_static: None,
                mesh_static: None,
                support_vertex_binary_linking: true,
                support_fragment_binary_linking: false,
                support_object_binary_linking: false,
                support_mesh_binary_linking: false,
                support_binary_linking: false,
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(31),
            linking: md::PipelineLinkingDesc::DynamicCompute {
                stage: None,
                static_linking: Some(Box::new(md::StageStaticLinking {
                    function_descriptors: vec![id(51)],
                    private_function_descriptors: Vec::new(),
                    groups: Vec::new(),
                })),
                support_binary_linking: true,
                thread_group_size_is_multiple_of_thread_execution_width: true,
                max_total_threads_per_threadgroup: 512,
                required_threads_per_threadgroup: [32, 16, 1],
                support_indirect_command_buffers: true,
            },
        },
    ];
    for record in records {
        let payload = record.encode().unwrap();
        assert_eq!(
            md::Record::decode(record.chunk_id(), &payload).unwrap(),
            record
        );
        assert!(ids::KNOWN.contains(&record.chunk_id()));
    }
}

#[test]
fn metal_content_records_round_trip() {
    for record in [
        md::Record::ContentBlocks {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(5),
            data_len: 65 << 10,
            keys: vec![[3; 16], [4; 16]],
        },
        md::Record::ContentReuse(lampas_model::ContentReuse {
            frame: 1,
            stage: ContentStage::End,
            resource: id(5),
            source: lampas_model::ContentSource::new(1, ContentStage::Start),
        }),
        md::Record::ContentPart {
            frame: 1,
            stage: ContentStage::End,
            resource: id(5),
            offset: 4,
            total: 12,
            data: vec![5; 4],
        },
        md::Record::ContentPartBlocks {
            frame: 1,
            stage: ContentStage::End,
            resource: id(5),
            offset: 4,
            total: 130,
            data_len: 65 << 10,
            keys: vec![[3; 16], [4; 16]],
        },
        md::Record::ContentPartReuse(lampas_model::ContentPartReuse {
            frame: 1,
            stage: ContentStage::End,
            resource: id(5),
            offset: 0,
            len: 4,
            total: 12,
            source: lampas_model::ContentSource::new(1, ContentStage::Start),
        }),
        md::Record::ContentStats {
            frame: 1,
            stats: lampas_model::ContentCaptureStats {
                captured: 2,
                captured_bytes: 80,
                skipped: 1,
                skipped_bytes: 8,
                reused: 1,
                reused_bytes: 40,
            },
        },
    ] {
        let payload = record.encode().unwrap();
        let decoded = md::Record::decode(record.chunk_id(), &payload).unwrap_or_else(|error| {
            panic!(
                "{} {:?} {}: {error}",
                record.chunk_id(),
                record,
                payload.len()
            )
        });
        assert_eq!(decoded, record, "{}", record.chunk_id());
        assert!(ids::KNOWN.contains(&record.chunk_id()));
    }
}

#[test]
fn metal_tensor_heap_and_machine_learning_round_trip() {
    let tensor = md::TensorDesc {
        dimensions: vec![4, 2],
        strides: Some(vec![1, 64]),
        data_type: md::TENSOR_DATA_TYPE_FLOAT16,
        usage: md::TENSOR_USAGE_COMPUTE | md::TENSOR_USAGE_MACHINE_LEARNING,
        resource_options: 0,
        buffer: Some(md::TensorBuffer {
            buffer: id(1),
            offset: 256,
        }),
    };
    assert_eq!(tensor.byte_len(), Some(68 * 2));
    assert!(tensor.contains_slice(&[1, 1], &[2, 1]));
    assert!(!tensor.contains_slice(&[3, 1], &[2, 1]));
    assert_eq!(md::TensorDesc::slice_elements(&[2, 3]), Some(6));
    assert_eq!(md::TensorDesc::slice_elements(&[]), Some(1));
    assert_eq!(
        md::tensor_data_type_size(md::TENSOR_DATA_TYPE_BFLOAT16),
        Some(2)
    );
    assert_eq!(md::tensor_data_type_size(999), None);
    assert_eq!(
        md::tensor_data_type_name(md::TENSOR_DATA_TYPE_FLOAT32),
        "float32"
    );

    let records = vec![
        md::Record::Resource {
            id: id(2),
            created: 1,
            resource: md::ResourceDesc {
                name: "weights".to_owned(),
                kind: md::ResourceKind::Tensor(tensor),
            },
        },
        md::Record::Resource {
            id: id(3),
            created: 1,
            resource: md::ResourceDesc {
                name: "intermediates".to_owned(),
                kind: md::ResourceKind::Heap(md::HeapDesc {
                    size: 4096,
                    resource_options: 0,
                    heap_type: 1,
                    sparse_page_size: 102,
                    max_compatible_placement_sparse_page_size: 103,
                }),
            },
        },
        md::Record::HeapPlacement {
            resource: id(1),
            heap: id(3),
            offset: Some(512),
        },
        md::Record::HeapPlacement {
            resource: id(2),
            heap: id(3),
            offset: None,
        },
        md::Record::MachineLearningPipeline {
            id: id(4),
            desc: md::MachineLearningPipelineDesc {
                function: id(5),
                input_dimensions: vec![md::TensorInputDimensions {
                    buffer_index: 1,
                    dimensions: vec![4, 2],
                }],
                bindings: vec![
                    md::MachineLearningBinding {
                        name: "input".to_owned(),
                        index: 1,
                        binding_type: md::BINDING_TYPE_TENSOR,
                        access: 0,
                        tensor_data_type: Some(md::TENSOR_DATA_TYPE_FLOAT16),
                        dimensions: Some(vec![4, 2]),
                    },
                    md::MachineLearningBinding {
                        name: "output".to_owned(),
                        index: 2,
                        binding_type: md::BINDING_TYPE_TENSOR,
                        access: 2,
                        tensor_data_type: Some(md::TENSOR_DATA_TYPE_FLOAT16),
                        dimensions: None,
                    },
                ],
                intermediates_heap_size: 2048,
            },
        },
    ];
    for record in records {
        let payload = record.encode().unwrap();
        assert_eq!(
            md::Record::decode(record.chunk_id(), &payload).unwrap(),
            record
        );
        assert!(ids::KNOWN.contains(&record.chunk_id()));
    }
    let commands = vec![
        md::Command::BeginMachineLearning,
        md::Command::SetMachineLearningPipelineState(Some(id(4))),
        md::Command::SetMachineLearningArgumentTable(Some(id(6))),
        md::Command::DispatchNetwork {
            intermediates_heap: id(3),
        },
        md::Command::EndEncoding,
        md::Command::BeginCompute,
        md::Command::CopyTensor {
            source: id(2),
            source_origin: vec![0, 0],
            source_dimensions: vec![2, 1],
            destination: id(2),
            destination_origin: vec![2, 1],
            destination_dimensions: vec![2, 1],
        },
        md::Command::EndEncoding,
        md::Command::SetMachineLearningPipelineState(None),
        md::Command::SetMachineLearningArgumentTable(None),
    ];
    for command in commands {
        let mut writer = lampas_core::binary::Writer::new();
        command.encode(&mut writer).unwrap();
        let payload = writer.finish();
        let mut reader = lampas_core::binary::Reader::new(&payload);
        assert_eq!(md::Command::decode(&mut reader).unwrap(), command);
        reader.finish().unwrap();
    }
}

#[test]
fn metal_sync_resources_and_commands_round_trip() {
    for record in [
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "fence".to_owned(),
                kind: md::ResourceKind::Fence,
            },
        },
        md::Record::Resource {
            id: id(2),
            created: 1,
            resource: md::ResourceDesc {
                name: "event".to_owned(),
                kind: md::ResourceKind::Event(md::EventDesc { shared: true }),
            },
        },
    ] {
        let payload = record.encode().unwrap();
        assert_eq!(
            md::Record::decode(record.chunk_id(), &payload).unwrap(),
            record
        );
    }
    for command in [
        md::Command::MemoryBarrier(md::MemoryBarrier {
            scope: md::BARRIER_SCOPE_BUFFERS | md::BARRIER_SCOPE_TEXTURES,
            after_stages: 2,
            before_stages: 1,
            resources: Vec::new(),
        }),
        md::Command::MemoryBarrier(md::MemoryBarrier {
            scope: 0,
            after_stages: 0,
            before_stages: 0,
            resources: vec![id(1), id(2)],
        }),
        md::Command::UpdateFence {
            fence: id(1),
            stages: Some(1),
        },
        md::Command::WaitForFence {
            fence: id(1),
            stages: None,
        },
        md::Command::SignalEvent {
            event: id(2),
            value: 7,
        },
        md::Command::WaitEvent {
            event: id(2),
            value: 8,
        },
    ] {
        let mut writer = lampas_core::binary::Writer::new();
        command.encode(&mut writer).unwrap();
        let payload = writer.finish();
        let mut reader = lampas_core::binary::Reader::new(&payload);
        assert_eq!(md::Command::decode(&mut reader).unwrap(), command);
        reader.finish().unwrap();
    }
}
