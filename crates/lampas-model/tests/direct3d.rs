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
        });
    }
    round_trip(md::Record::Resource {
        id: id(4),
        resource: texture_resource(),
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
        submission: md::Submission {
            queue: 0,
            commands: all_commands(),
        },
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
    assert!(matches!(
        md::Record::decode(lampas_format::ids::D3D_WARNING, &[1, 0, 0]),
        Err(Error::Binary(_))
    ));
    assert!(matches!(
        md::Record::decode(lampas_format::ids::CAPTURE_INFO, &[]),
        Err(Error::UnknownChunk(_))
    ));
}
