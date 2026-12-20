use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_format::Verification;
use lampas_metal::file::{self, Capture};
use lampas_metal::layout;
use lampas_model::ContentStage;
use lampas_model::metal as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-metal-file-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn texture_desc() -> md::TextureDesc {
    md::TextureDesc {
        texture_type: layout::TEXTURE_TYPE_2D,
        pixel_format: 70,
        width: 2,
        height: 2,
        depth: 1,
        mipmap_level_count: 2,
        sample_count: 1,
        array_length: 1,
        usage: 5,
        options: 0,
    }
}

fn records() -> Vec<md::Record> {
    let texture = texture_desc();
    let size = layout::content_size(&md::ResourceDesc {
        name: "image".to_owned(),
        kind: md::ResourceKind::Texture(texture),
    })
    .unwrap();
    let size = usize::try_from(size).unwrap();
    vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            executable: "probe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 3,
        }),
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "buffer".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 8,
                    options: 0,
                }),
            },
        },
        md::Record::Resource {
            id: id(2),
            created: 1,
            resource: md::ResourceDesc {
                name: "image".to_owned(),
                kind: md::ResourceKind::Texture(texture),
            },
        },
        md::Record::Library {
            id: id(3),
            library: md::Library {
                source: true,
                data: b"vertex float4 v(uint id [[vertex_id]]) { return float4(1); }".to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(4),
            function: md::Function {
                library: id(3),
                name: "v".to_owned(),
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
                            format: 30,
                            offset: 0,
                            buffer_index: 0,
                        }),
                        None,
                        Some(md::VertexAttributeDesc {
                            format: 29,
                            offset: 12,
                            buffer_index: 1,
                        }),
                    ],
                    layouts: vec![
                        md::VertexBufferLayoutDesc {
                            stride: 24,
                            step_function: 1,
                            step_rate: 1,
                        },
                        md::VertexBufferLayoutDesc {
                            stride: 8,
                            step_function: 2,
                            step_rate: 1,
                        },
                    ],
                }),
                color_attachments: vec![Some(md::ColorAttachmentDesc {
                    pixel_format: 70,
                    blending_state: 0,
                    source_rgb_blend_factor: 1,
                    destination_rgb_blend_factor: 0,
                    rgb_blend_operation: 0,
                    source_alpha_blend_factor: 1,
                    destination_alpha_blend_factor: 0,
                    alpha_blend_operation: 0,
                    write_mask: 0xf,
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
            }),
        },
        md::Record::Sampler {
            id: id(6),
            desc: md::SamplerDesc {
                min_filter: 1,
                mag_filter: 1,
                mip_filter: 1,
                max_anisotropy: 1,
                s_address_mode: 0,
                t_address_mode: 0,
                r_address_mode: 0,
                border_color: 0,
                reduction_mode: 0,
                normalized_coordinates: true,
                lod_min_clamp: 0.0,
                lod_max_clamp: 16.0,
                lod_average: false,
                lod_bias: 0.0,
                compare_function: 0,
                support_argument_buffers: false,
            },
        },
        md::Record::TextureViewPool {
            id: id(200),
            desc: md::TextureViewPoolDesc {
                resource_view_count: 4,
            },
        },
        md::Record::TextureView {
            id: id(201),
            desc: md::TextureViewDesc {
                pool: id(200),
                index: 0,
                source: md::TextureViewSource::Texture {
                    texture: id(2),
                    descriptor: Some(md::TextureViewDescriptorDesc {
                        pixel_format: 70,
                        texture_type: layout::TEXTURE_TYPE_2D,
                        level_location: 1,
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
            id: id(202),
            desc: md::TextureViewDesc {
                pool: id(200),
                index: 1,
                source: md::TextureViewSource::Buffer {
                    buffer: id(1),
                    descriptor: md::TextureDesc {
                        texture_type: layout::TEXTURE_TYPE_2D,
                        pixel_format: 70,
                        width: 1,
                        height: 1,
                        depth: 1,
                        mipmap_level_count: 1,
                        sample_count: 1,
                        array_length: 1,
                        usage: 1,
                        options: 0,
                    },
                    offset: 0,
                    bytes_per_row: 4,
                },
            },
        },
        md::Record::ResidencySet {
            id: id(203),
            desc: md::ResidencySetDesc {
                initial_capacity: 4,
            },
        },
        md::Record::ResidencySetState {
            set: id(203),
            state: md::ResidencySetState {
                resources: vec![id(1), id(2)],
                committed: true,
                requested: true,
            },
        },
        md::Record::ResidencySetQueueBinding {
            set: id(203),
            attached: true,
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginRenderPass(md::RenderPassDesc {
                    color_attachments: vec![Some(md::RenderPassAttachment {
                        texture: id(2),
                        level: 0,
                        slice: 0,
                        depth_plane: 0,
                        load_action: 2,
                        store_action: 1,
                        clear_color: [0.0, 0.25, 0.5, 1.0],
                        clear_depth: 0.0,
                        clear_stencil: 0,
                        resolve_texture: None,
                        resolve_level: 0,
                        resolve_slice: 0,
                        resolve_depth_plane: 0,
                    })],
                    depth_attachment: None,
                    stencil_attachment: None,
                    render_target_width: 0,
                    render_target_height: 0,
                    render_target_array_length: 0,
                    default_raster_sample_count: 0,
                    visibility_result_buffer: None,
                    encoder_options: 0,
                    support_color_attachment_mapping: false,
                }),
                md::Command::SetRenderPipelineState(Some(id(5))),
                md::Command::SetVertexBytes {
                    index: 0,
                    data: vec![1, 2, 3, 4],
                },
                md::Command::SetViewport(md::Viewport {
                    origin_x: 0.0,
                    origin_y: 0.0,
                    width: 2.0,
                    height: 2.0,
                    znear: 0.0,
                    zfar: 1.0,
                }),
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 3,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::DrawPrimitivesIndirect {
                    primitive_type: 3,
                    indirect_buffer: id(1),
                    indirect_buffer_offset: 0,
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::Present {
            frame: 1,
            texture: id(2),
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: vec![0; 8],
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            data: vec![1; 8],
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(2),
            data: (0..size).map(|value| value as u8).collect(),
        },
    ]
}

#[test]
fn metal_capture_file_round_trips_and_validates() {
    let dir = TempDir::new("roundtrip");
    let path = dir.path().join("metal.lcap");
    file::write(&path, &records()).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.device.as_ref().unwrap().name, "Apple GPU");
    assert_eq!(capture.resources.len(), 2);
    assert_eq!(capture.functions.len(), 1);
    assert_eq!(capture.frames.len(), 1);
    assert_eq!(capture.select_frame(None).unwrap(), 1);
    assert!(capture.select_frame(Some(2)).is_err());
    assert_eq!(capture.presented_image(1), Some(id(2)));
    assert_eq!(
        capture.content(1, id(1), ContentStage::End).unwrap(),
        &[1u8; 8]
    );
    assert_eq!(capture.frames[&1].commands.len(), 7);
    assert_eq!(capture.texture_view_pools.len(), 1);
    assert_eq!(capture.texture_views.len(), 2);
    assert_eq!(capture.residency_sets.len(), 1);
    let residency = &capture.residency_set_states[&id(203)];
    assert_eq!(residency.resources, vec![id(1), id(2)]);
    assert!(residency.committed);
    assert!(residency.requested);
    assert!(capture.residency_set_attached.contains(&id(203)));
    let summary = file::summary(&capture);
    assert!(summary.contains("graphics Metal"));
    assert!(summary.contains("resources 2"));
    assert!(summary.contains("textureViewPools 1"));
    assert!(summary.contains("textureViews 2"));
    assert!(summary.contains("residencySets 1"));
    assert!(summary.contains("frame 1 present image 2"));
    let validation = file::validate_text(&capture);
    assert!(validation.contains("api Metal"));
    assert!(validation.contains("valid "));
    assert!(validation.contains("textureViewPools 1"));

    let mut capture = capture;
    capture
        .override_start_content(1, id(1), vec![9; 8])
        .unwrap();
    assert_eq!(
        capture.content(1, id(1), ContentStage::Start).unwrap(),
        &[9u8; 8]
    );
    let error = capture
        .override_start_content(1, id(1), vec![9; 7])
        .unwrap_err();
    assert!(error.to_string().contains("expected 8"), "{error}");
    let error = capture
        .override_start_content(1, id(99), vec![9; 8])
        .unwrap_err();
    assert!(error.to_string().contains("resource 99"), "{error}");
    let error = capture
        .override_start_content(9, id(1), vec![9; 8])
        .unwrap_err();
    assert!(error.to_string().contains("frame 9"), "{error}");
}

#[test]
fn metal_capture_file_reuses_start_content_and_reports_stats() {
    let dir = TempDir::new("reuse");
    let mut records = records();
    records.retain(|record| {
        !matches!(
            record,
            md::Record::Content {
                frame: 1,
                stage: ContentStage::End,
                resource,
                ..
            } if *resource == id(1)
        )
    });
    let stats = lampas_model::ContentCaptureStats {
        captured: 2,
        captured_bytes: 44,
        skipped: 1,
        skipped_bytes: 20,
        reused: 1,
        reused_bytes: 8,
    };
    records.push(md::Record::ContentReuse(lampas_model::ContentReuse {
        frame: 1,
        stage: ContentStage::End,
        resource: id(1),
        source: lampas_model::ContentSource::new(1, ContentStage::Start),
    }));
    records.push(md::Record::ContentStats { frame: 1, stats });
    let path = dir.path().join("reuse.lcap");
    file::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(
        capture.content(1, id(1), ContentStage::End).unwrap(),
        &[0u8; 8]
    );
    assert!(capture.content_end_resources(1).contains(&id(1)));
    assert_eq!(capture.content_stats.get(&1), Some(&stats));
    let text = file::summary(&capture);
    assert!(
        text.contains(
            "contentCapture captured=2 capturedBytes=44 skipped=1 skippedBytes=20 reused=1 reusedBytes=8"
        ),
        "{text}"
    );
    let mut invalid = records;
    invalid.retain(|record| {
        !matches!(
            record,
            md::Record::Content {
                frame: 1,
                stage: ContentStage::Start,
                resource,
                ..
            } if *resource == id(1)
        )
    });
    let invalid_path = dir.path().join("invalid-reuse.lcap");
    file::write(&invalid_path, &invalid).unwrap();
    let error = Capture::load(&invalid_path, Verification::Complete).unwrap_err();
    assert!(
        error.to_string().contains("reuses missing start content"),
        "{error}"
    );
}

#[test]
fn metal_capture_validates_metal4_attachment_views_barriers_and_store_actions() {
    let dir = TempDir::new("metal4-views");
    let write_and_load = |name: &str, records: Vec<md::Record>| {
        let path = dir.path().join(name);
        file::write(&path, &records).unwrap();
        Capture::load(&path, Verification::Complete)
    };
    let mut attachment_records = records();
    for record in &mut attachment_records {
        if let md::Record::Commands { commands, .. } = record
            && let Some(md::Command::BeginRenderPass(pass)) = commands.first_mut()
        {
            pass.support_color_attachment_mapping = true;
            commands.insert(
                2,
                md::Command::SetColorAttachmentMap(Some(md::ColorAttachmentMapping {
                    physical: [1, 0, 2, 3, 4, 5, 6, 7],
                })),
            );
            commands.insert(3, md::Command::SetColorAttachmentMap(None));
            commands.insert(
                4,
                md::Command::SetColorStoreAction {
                    action: 1,
                    index: 0,
                },
            );
            commands.insert(5, md::Command::SetDepthStoreAction(2));
            commands.insert(6, md::Command::SetStencilStoreAction(0));
            commands.insert(
                7,
                md::Command::Barrier(md::Barrier {
                    kind: md::BARRIER_CONSUMER,
                    after_stages: md::BARRIER_KNOWN_STAGES,
                    before_stages: md::BARRIER_ALL_STAGES,
                    visibility: 3,
                }),
            );
            commands.insert(
                8,
                md::Command::Barrier(md::Barrier {
                    kind: md::BARRIER_PRODUCER,
                    after_stages: 1 << 1,
                    before_stages: 1 << 27,
                    visibility: 1,
                }),
            );
            commands.insert(
                9,
                md::Command::Barrier(md::Barrier {
                    kind: md::BARRIER_ENCODER,
                    after_stages: 1 << 0,
                    before_stages: 1 << 4,
                    visibility: 0,
                }),
            );
            break;
        }
    }
    let path = dir.path().join("attachment.lcap");
    file::write(&path, &attachment_records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let report = lampas_metal::validation::validate_frame(&capture, 1, None);
    assert_eq!(report.errors, 0, "{report:?}");
    assert!(file::validate_text(&capture).contains("valid "));

    let mut missing_pool = records();
    for record in &mut missing_pool {
        if let md::Record::TextureView { desc, .. } = record
            && desc.pool == id(200)
        {
            desc.pool = id(999);
            break;
        }
    }
    let error = write_and_load("missing-pool.lcap", missing_pool).unwrap_err();
    assert!(
        matches!(error, file::Error::MissingObject { kind: "texture view pool", id } if id == 999),
        "{error}"
    );

    let mut out_of_range = records();
    for record in &mut out_of_range {
        if let md::Record::TextureView { desc, .. } = record
            && desc.pool == id(200)
        {
            desc.index = 4;
            break;
        }
    }
    let error = write_and_load("slot.lcap", out_of_range).unwrap_err();
    assert!(error.to_string().contains("beyond pool"), "{error}");

    let mut bad_levels = records();
    for record in &mut bad_levels {
        if let md::Record::TextureView { desc, .. } = record
            && let md::TextureViewSource::Texture {
                descriptor: Some(descriptor),
                ..
            } = &mut desc.source
        {
            descriptor.level_location = 1;
            descriptor.level_length = 2;
            break;
        }
    }
    let error = write_and_load("levels.lcap", bad_levels).unwrap_err();
    assert!(
        error.to_string().contains("exceeds 2 mip levels"),
        "{error}"
    );

    let mut bad_swizzle = records();
    for record in &mut bad_swizzle {
        if let md::Record::TextureView { desc, .. } = record
            && let md::TextureViewSource::Texture {
                descriptor: Some(descriptor),
                ..
            } = &mut desc.source
        {
            descriptor.swizzle[2] = 6;
            break;
        }
    }
    let error = write_and_load("swizzle.lcap", bad_swizzle).unwrap_err();
    assert!(error.to_string().contains("swizzle"), "{error}");

    let mut bad_buffer = records();
    for record in &mut bad_buffer {
        if let md::Record::TextureView { desc, .. } = record
            && let md::TextureViewSource::Buffer {
                offset,
                bytes_per_row,
                descriptor,
                ..
            } = &mut desc.source
        {
            *offset = 9;
            *bytes_per_row = 0;
            descriptor.texture_type = 10;
            break;
        }
    }
    let error = write_and_load("buffer.lcap", bad_buffer).unwrap_err();
    assert!(error.to_string().contains("offset 9 exceeds"), "{error}");

    let mut bad_residency = records();
    for record in &mut bad_residency {
        if let md::Record::ResidencySetState { state, .. } = record {
            state.resources = vec![id(200)];
            break;
        }
    }
    let error = write_and_load("residency.lcap", bad_residency).unwrap_err();
    assert!(
        matches!(error, file::Error::MissingObject { kind: "residency allocation", id } if id == 200),
        "{error}"
    );

    let mut bad_map = records();
    for record in &mut bad_map {
        if let md::Record::Commands { commands, .. } = record
            && let Some(md::Command::BeginRenderPass(pass)) = commands.first_mut()
        {
            pass.support_color_attachment_mapping = true;
            commands.insert(
                1,
                md::Command::SetColorAttachmentMap(Some(md::ColorAttachmentMapping {
                    physical: [8, 1, 2, 3, 4, 5, 6, 7],
                })),
            );
            break;
        }
    }
    let error = write_and_load("map.lcap", bad_map).unwrap_err();
    assert!(
        error.to_string().contains("color attachment map exceeds"),
        "{error}"
    );

    let mut bad_barrier = records();
    for record in &mut bad_barrier {
        if let md::Record::Commands { commands, .. } = record
            && let Some(md::Command::EndEncoding) = commands.last()
        {
            commands.insert(
                commands.len() - 1,
                md::Command::Barrier(md::Barrier {
                    kind: md::BARRIER_CONSUMER,
                    after_stages: 1 << 25,
                    before_stages: 1,
                    visibility: 0,
                }),
            );
            break;
        }
    }
    let error = write_and_load("barrier.lcap", bad_barrier).unwrap_err();
    assert!(error.to_string().contains("barrier stages"), "{error}");
}

fn binary_linking_records() -> Vec<md::Record> {
    let mut records = records();
    records.extend([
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
                    max_call_stack_depth: 4,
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
        md::Record::ComputePipeline {
            id: id(22),
            desc: md::ComputePipelineDesc { function: id(4) },
        },
        md::Record::ComputePipeline {
            id: id(21),
            desc: md::ComputePipelineDesc { function: id(4) },
        },
        md::Record::PipelineLinking {
            pipeline: id(21),
            linking: md::PipelineLinkingDesc::DerivedCompute {
                base: id(22),
                binary_functions: vec![id(20)],
            },
        },
    ]);
    records
}

#[test]
fn metal_capture_validates_binary_functions_and_pipeline_linking() {
    let dir = TempDir::new("binary-functions");
    let path = dir.path().join("capture.lcap");
    file::write(&path, &binary_linking_records()).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(
        capture.binary_functions[&id(20)],
        md::BinaryFunction {
            name: "linked".to_owned(),
            function: id(4),
            options: 2,
        }
    );
    assert!(matches!(
        capture.pipeline_linking[&id(5)],
        md::PipelineLinkingDesc::DynamicRender { .. }
    ));
    assert!(matches!(
        capture.pipeline_linking[&id(21)],
        md::PipelineLinkingDesc::DerivedCompute { base, .. } if base == id(22)
    ));
    let summary = file::summary(&capture);
    assert!(summary.contains("binaryFunctions 1"), "{summary}");
    let validation = file::validate_text(&capture);
    assert!(validation.contains("binaryFunctions 1"), "{validation}");
    assert!(validation.contains("valid "), "{validation}");

    let write_and_load = |name: &str, records: Vec<md::Record>| {
        let path = dir.path().join(name);
        file::write(&path, &records).unwrap();
        Capture::load(&path, Verification::Complete).unwrap_err()
    };

    let mut missing_function = binary_linking_records();
    for record in &mut missing_function {
        if let md::Record::BinaryFunction { binary, .. } = record {
            binary.function = id(99);
        }
    }
    let error = write_and_load("missing-function.lcap", missing_function);
    assert!(
        matches!(error, file::Error::MissingObject { id, .. } if id == 99),
        "{error}"
    );

    let mut missing_binary = binary_linking_records();
    for record in &mut missing_binary {
        if let md::Record::PipelineLinking {
            linking: md::PipelineLinkingDesc::DynamicRender { vertex, .. },
            ..
        } = record
            && let Some(stage) = vertex
        {
            stage.binary_functions = vec![id(99)];
        }
    }
    let error = write_and_load("missing-binary.lcap", missing_binary);
    assert!(
        matches!(error, file::Error::MissingObject { id, .. } if id == 99),
        "{error}"
    );

    let mut missing_base = binary_linking_records();
    for record in &mut missing_base {
        if let md::Record::PipelineLinking {
            linking: md::PipelineLinkingDesc::DerivedCompute { base, .. },
            ..
        } = record
        {
            *base = id(99);
        }
    }
    let error = write_and_load("missing-base.lcap", missing_base);
    assert!(
        matches!(error, file::Error::MissingObject { id, .. } if id == 99),
        "{error}"
    );
}

fn legacy_linked_records() -> Vec<md::Record> {
    let mut records = records();
    records.extend([
        md::Record::Function {
            id: id(20),
            function: md::Function {
                library: id(3),
                name: "intersect".to_owned(),
            },
        },
        md::Record::FunctionDescriptor {
            id: id(20),
            descriptor: md::FunctionDescriptor::Legacy {
                name: "intersect".to_owned(),
                specialized_name: None,
                options: 0,
                constants: vec![md::FunctionConstant {
                    location: md::FunctionConstantLocation::Index(0),
                    data_type: 3,
                    data: 2.0f32.to_le_bytes().to_vec(),
                }],
                intersection: true,
            },
        },
        md::Record::ComputePipeline {
            id: id(21),
            desc: md::ComputePipelineDesc { function: id(4) },
        },
        md::Record::PipelineLinking {
            pipeline: id(5),
            linking: md::PipelineLinkingDesc::LinkedRender {
                vertex: Some(Box::new(md::LinkedFunctionSet {
                    functions: vec![id(4)],
                    binary_functions: vec![id(20)],
                    private_functions: Vec::new(),
                    groups: vec![md::FunctionGroup {
                        name: "triangle".to_owned(),
                        functions: vec![id(20)],
                    }],
                })),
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
            pipeline: id(21),
            linking: md::PipelineLinkingDesc::LinkedCompute {
                thread_group_size_is_multiple_of_thread_execution_width: true,
                max_total_threads_per_threadgroup: 512,
                required_threads_per_threadgroup: [16, 16, 1],
                support_indirect_command_buffers: false,
                support_adding_binary_functions: true,
                max_call_stack_depth: 4,
                linked: Some(Box::new(md::LinkedFunctionSet {
                    functions: vec![id(4)],
                    binary_functions: Vec::new(),
                    private_functions: vec![id(20)],
                    groups: Vec::new(),
                })),
                preloaded_libraries: Vec::new(),
            },
        },
    ]);
    records
}

#[test]
fn metal_capture_validates_linked_functions_and_legacy_function_descriptors() {
    let dir = TempDir::new("linked-functions");
    let path = dir.path().join("capture.lcap");
    file::write(&path, &legacy_linked_records()).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert!(matches!(
        capture.pipeline_linking[&id(5)],
        md::PipelineLinkingDesc::LinkedRender { .. }
    ));
    assert!(matches!(
        capture.pipeline_linking[&id(21)],
        md::PipelineLinkingDesc::LinkedCompute { .. }
    ));
    assert!(matches!(
        capture.function_descriptors[&id(20)],
        md::FunctionDescriptor::Legacy {
            intersection: true,
            ..
        }
    ));
    let summary = file::summary(&capture);
    assert!(summary.contains("pipelineLinking 2"), "{summary}");
    let validation = file::validate_text(&capture);
    assert!(validation.contains("pipelineLinking 2"), "{validation}");

    let write_and_load = |name: &str, records: Vec<md::Record>| {
        let path = dir.path().join(name);
        file::write(&path, &records).unwrap();
        Capture::load(&path, Verification::Complete).unwrap_err()
    };

    let mut missing_linked = legacy_linked_records();
    for record in &mut missing_linked {
        if let md::Record::PipelineLinking {
            linking: md::PipelineLinkingDesc::LinkedRender { vertex, .. },
            ..
        } = record
            && let Some(set) = vertex
        {
            set.functions = vec![id(99)];
        }
    }
    let error = write_and_load("missing-linked.lcap", missing_linked);
    assert!(
        matches!(error, file::Error::MissingObject { id, .. } if id == 99),
        "{error}"
    );

    let mut wrong_kind = legacy_linked_records();
    for record in &mut wrong_kind {
        if let md::Record::PipelineLinking { pipeline, linking } = record
            && *pipeline == id(5)
        {
            *linking = md::PipelineLinkingDesc::LinkedCompute {
                thread_group_size_is_multiple_of_thread_execution_width: false,
                max_total_threads_per_threadgroup: 0,
                required_threads_per_threadgroup: [0, 0, 0],
                support_indirect_command_buffers: false,
                support_adding_binary_functions: false,
                max_call_stack_depth: 0,
                linked: None,
                preloaded_libraries: Vec::new(),
            };
        }
    }
    let error = write_and_load("wrong-kind.lcap", wrong_kind);
    assert!(
        error.to_string().contains("not a compute pipeline"),
        "{error}"
    );

    let mut bad_constants = legacy_linked_records();
    for record in &mut bad_constants {
        if let md::Record::FunctionDescriptor {
            descriptor: md::FunctionDescriptor::Legacy { constants, .. },
            ..
        } = record
        {
            constants[0].data = vec![0; 3];
        }
    }
    let error = write_and_load("bad-constants.lcap", bad_constants);
    assert!(error.to_string().contains("expected 4"), "{error}");
}

#[test]
fn metal_capture_layout_reports_subresources() {
    let slices = layout::texture_layout(&texture_desc()).unwrap();
    assert_eq!(slices.len(), 2);
    assert_eq!(slices[0].row_bytes, 8);
    assert_eq!(slices[0].rows, 2);
    assert_eq!(slices[0].len, 16);
    assert_eq!(slices[1].offset, 16);
    assert_eq!(slices[1].row_bytes, 4);
    assert_eq!(slices[1].rows, 1);
    assert_eq!(slices[1].len, 4);
    let total = layout::content_size(&md::ResourceDesc {
        name: "image".to_owned(),
        kind: md::ResourceKind::Texture(texture_desc()),
    })
    .unwrap();
    assert_eq!(total, 20);
    assert_eq!(
        layout::pixel_format_name(texture_desc().pixel_format),
        "R8G8B8A8_UNORM"
    );
}

#[test]
fn metal_capture_layout_covers_compressed_block_formats() {
    let cases = [
        (130, "BC1_RGBA_UNORM_BLOCK", 4, 4, 8),
        (150, "BC6H_SFLOAT_BLOCK", 4, 4, 16),
        (153, "BC7_SRGB_BLOCK", 4, 4, 16),
        (170, "EAC_R11_UNORM_BLOCK", 4, 4, 8),
        (176, "EAC_R11G11_SNORM_BLOCK", 4, 4, 16),
        (180, "ETC2_R8G8B8_UNORM_BLOCK", 4, 4, 8),
        (183, "ETC2_R8G8B8A1_SRGB_BLOCK", 4, 4, 8),
        (186, "ASTC_4x4_SRGB_BLOCK", 4, 4, 16),
        (212, "ASTC_8x8_UNORM_BLOCK", 8, 8, 16),
        (222, "ASTC_4x4_SFLOAT_BLOCK", 4, 4, 16),
        (236, "ASTC_12x12_SFLOAT_BLOCK", 12, 12, 16),
    ];
    for (code, name, block_width, block_height, block_bytes) in cases {
        assert_eq!(layout::pixel_format_name(code), name);
        let desc = md::TextureDesc {
            texture_type: layout::TEXTURE_TYPE_2D,
            pixel_format: code,
            width: block_width + 1,
            height: block_height,
            depth: 1,
            mipmap_level_count: 1,
            sample_count: 1,
            array_length: 1,
            usage: 5,
            options: 0,
        };
        let slices = layout::texture_layout(&desc).unwrap();
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].row_bytes, block_bytes * 2);
        assert_eq!(slices[0].rows, 1);
        assert_eq!(slices[0].len, u64::from(block_bytes) * 2);
    }
}

#[test]
fn metal_capture_layout_covers_packed_ycbcr_formats() {
    for (code, name) in [(240, "G8B8G8R8_422_UNORM"), (241, "B8G8R8G8_422_UNORM")] {
        assert_eq!(layout::pixel_format_name(code), name);
        let desc = md::TextureDesc {
            texture_type: layout::TEXTURE_TYPE_2D,
            pixel_format: code,
            width: 4,
            height: 2,
            depth: 1,
            mipmap_level_count: 1,
            sample_count: 1,
            array_length: 1,
            usage: 5,
            options: 0,
        };
        let slices = layout::texture_layout(&desc).unwrap();
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].row_bytes, 8);
        assert_eq!(slices[0].rows, 2);
        assert_eq!(slices[0].len, 16);
        let mut invalid = desc;
        invalid.width = 3;
        assert!(layout::texture_layout(&invalid).is_err());
        let mut mipmapped = desc;
        mipmapped.mipmap_level_count = 2;
        assert!(layout::texture_layout(&mipmapped).is_err());
    }
}

#[test]
fn metal_capture_layout_orders_multisample_slices() {
    let mut desc = texture_desc();
    desc.texture_type = layout::TEXTURE_TYPE_2D_MULTISAMPLE;
    desc.sample_count = 4;
    desc.mipmap_level_count = 1;
    let slices = layout::texture_layout(&desc).unwrap();
    assert_eq!(slices.len(), 4);
    for (index, slice) in slices.iter().enumerate() {
        assert_eq!(slice.sample, index as u32);
        assert_eq!(slice.mip, 0);
        assert_eq!(slice.layer, 0);
        assert_eq!(slice.offset, index as u64 * 16);
        assert_eq!(slice.len, 16);
    }
    assert_eq!(
        layout::content_size(&md::ResourceDesc {
            name: "msaa".to_owned(),
            kind: md::ResourceKind::Texture(desc),
        })
        .unwrap(),
        64
    );
    let mut array = desc;
    array.texture_type = layout::TEXTURE_TYPE_2D_MULTISAMPLE_ARRAY;
    array.array_length = 2;
    let slices = layout::texture_layout(&array).unwrap();
    assert_eq!(slices.len(), 8);
    assert_eq!(
        slices
            .iter()
            .map(|slice| (slice.layer, slice.sample, slice.offset))
            .collect::<Vec<_>>(),
        (0..2u32)
            .flat_map(|layer| {
                (0..4u32).map(move |sample| (layer, sample, u64::from(layer * 4 + sample) * 16))
            })
            .collect::<Vec<_>>()
    );
    let mut wrong_type = desc;
    wrong_type.texture_type = layout::TEXTURE_TYPE_2D;
    assert!(layout::texture_layout(&wrong_type).is_err());
    let mut wrong_samples = desc;
    wrong_samples.sample_count = 1;
    assert!(layout::texture_layout(&wrong_samples).is_err());
    let mut mips = desc;
    mips.mipmap_level_count = 2;
    assert!(layout::texture_layout(&mips).is_err());
    let mut compressed = desc;
    compressed.pixel_format = 130;
    assert!(layout::texture_layout(&compressed).is_err());
}

fn indirect_capture_records() -> Vec<md::Record> {
    let texture = md::TextureDesc {
        texture_type: layout::TEXTURE_TYPE_2D,
        pixel_format: 70,
        width: 2,
        height: 2,
        depth: 1,
        mipmap_level_count: 1,
        sample_count: 1,
        array_length: 1,
        usage: 5,
        options: 0,
    };
    let icb = md::IndirectCommandBufferDesc {
        command_types: 1,
        inherit_pipeline_state: false,
        inherit_buffers: false,
        inherit_depth_stencil_state: false,
        inherit_depth_bias: false,
        inherit_depth_clip_mode: false,
        inherit_cull_mode: false,
        inherit_front_facing_winding: false,
        inherit_triangle_fill_mode: false,
        max_command_count: 3,
        max_vertex_buffer_bind_count: 1,
        max_fragment_buffer_bind_count: 0,
        max_kernel_buffer_bind_count: 0,
        max_kernel_threadgroup_memory_bind_count: 0,
        max_object_buffer_bind_count: 0,
        max_mesh_buffer_bind_count: 0,
        max_object_threadgroup_memory_bind_count: 0,
        support_ray_tracing: false,
        support_dynamic_attribute_stride: false,
        support_color_attachment_mapping: false,
        options: 0,
    };
    let size = layout::content_size(&md::ResourceDesc {
        name: "image".to_owned(),
        kind: md::ResourceKind::Texture(texture),
    })
    .unwrap() as usize;
    vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            executable: "probe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 3,
        }),
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "vertex".to_owned(),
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
                name: "icb".to_owned(),
                kind: md::ResourceKind::IndirectCommandBuffer(icb),
            },
        },
        md::Record::Resource {
            id: id(3),
            created: 1,
            resource: md::ResourceDesc {
                name: "image".to_owned(),
                kind: md::ResourceKind::Texture(texture),
            },
        },
        md::Record::Resource {
            id: id(4),
            created: 1,
            resource: md::ResourceDesc {
                name: "range".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 8,
                    options: 0,
                }),
            },
        },
        md::Record::Library {
            id: id(5),
            library: md::Library {
                source: true,
                data: b"vertex float4 v(uint id [[vertex_id]]) { return float4(1); }".to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(6),
            function: md::Function {
                library: id(5),
                name: "v".to_owned(),
            },
        },
        md::Record::RenderPipeline {
            id: id(7),
            pipeline: md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
                vertex_function: id(6),
                fragment_function: None,
                vertex_descriptor: None,
                color_attachments: vec![Some(md::ColorAttachmentDesc {
                    pixel_format: 70,
                    blending_state: 0,
                    source_rgb_blend_factor: 1,
                    destination_rgb_blend_factor: 0,
                    rgb_blend_operation: 0,
                    source_alpha_blend_factor: 1,
                    destination_alpha_blend_factor: 0,
                    alpha_blend_operation: 0,
                    write_mask: 0xf,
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
            }),
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginRenderPass(md::RenderPassDesc {
                    color_attachments: vec![Some(md::RenderPassAttachment {
                        texture: id(3),
                        level: 0,
                        slice: 0,
                        depth_plane: 0,
                        load_action: 2,
                        store_action: 1,
                        clear_color: [0.0; 4],
                        clear_depth: 0.0,
                        clear_stencil: 0,
                        resolve_texture: None,
                        resolve_level: 0,
                        resolve_slice: 0,
                        resolve_depth_plane: 0,
                    })],
                    depth_attachment: None,
                    stencil_attachment: None,
                    render_target_width: 2,
                    render_target_height: 2,
                    render_target_array_length: 0,
                    default_raster_sample_count: 0,
                    visibility_result_buffer: None,
                    encoder_options: 0,
                    support_color_attachment_mapping: false,
                }),
                md::Command::ExecuteIndirect {
                    buffer: id(2),
                    range: md::IndirectRange::Range {
                        location: 0,
                        length: 1,
                    },
                },
                md::Command::ExecuteIndirect {
                    buffer: id(2),
                    range: md::IndirectRange::Buffer {
                        buffer: id(4),
                        offset: 0,
                    },
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::IndirectCommands {
            frame: 1,
            buffer: id(2),
            slots: vec![vec![
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    Some(id(7)),
                )),
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetVertexBuffer {
                    index: 0,
                    resource: Some(id(1)),
                    offset: 0,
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
            ]],
        },
        md::Record::Present {
            frame: 1,
            texture: id(3),
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(3),
            data: (0..size).map(|value| value as u8).collect(),
        },
    ]
}

fn acceleration_records() -> Vec<md::Record> {
    let descriptor = md::AccelerationStructureDescriptor::Primitive(md::PrimitiveDescriptor {
        usage: 1,
        motion_start_border_mode: 0,
        motion_end_border_mode: 0,
        motion_start_time_bits: 0.0f32.to_bits(),
        motion_end_time_bits: 1.0f32.to_bits(),
        motion_keyframe_count: 1,
        geometries: vec![md::GeometryDescriptor {
            intersection_function_table_offset: 0,
            opaque: false,
            allow_duplicate_intersection_function_invocation: true,
            primitive_data_buffer: None,
            primitive_data_stride: 0,
            primitive_data_element_size: 0,
            geometry: md::GeometryKind::Triangles(md::TriangleGeometry {
                vertex_buffers: vec![md::BufferSlice {
                    buffer: id(1),
                    offset: 0,
                }],
                vertex_stride: 12,
                vertex_format: md::acceleration::VERTEX_FORMAT_FLOAT3,
                index_buffer: Some(md::BufferSlice {
                    buffer: id(2),
                    offset: 0,
                }),
                index_type: md::acceleration::INDEX_TYPE_UINT16,
                triangle_count: 1,
                transformation_matrix: None,
                transformation_matrix_layout: md::acceleration::MATRIX_LAYOUT_COLUMN_MAJOR,
            }),
        }],
    });
    let vertices: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    let indices: Vec<u8> = [0u16, 1, 2]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            executable: "probe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 3,
        }),
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "vertices".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: vertices.len() as u64,
                    options: 0,
                }),
            },
        },
        md::Record::Resource {
            id: id(2),
            created: 1,
            resource: md::ResourceDesc {
                name: "indices".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: indices.len() as u64,
                    options: 0,
                }),
            },
        },
        md::Record::Resource {
            id: id(3),
            created: 1,
            resource: md::ResourceDesc {
                name: "scratch".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 256,
                    options: 0,
                }),
            },
        },
        md::Record::Resource {
            id: id(4),
            created: 1,
            resource: md::ResourceDesc {
                name: "blas".to_owned(),
                kind: md::ResourceKind::AccelerationStructure(md::AccelerationStructureDesc {
                    size: 1024,
                    descriptor: Some(descriptor.clone()),
                }),
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginAccelerationStructure,
                md::Command::BuildAccelerationStructure {
                    destination: id(4),
                    descriptor,
                    scratch_buffer: id(3),
                    scratch_offset: 0,
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            data: vertices,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(2),
            data: indices,
        },
    ]
}

#[test]
fn metal_acceleration_structure_capture_validates_and_rejects_corruption() {
    let dir = TempDir::new("acceleration");
    let path = dir.path().join("metal.lcap");
    file::write(&path, &acceleration_records()).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.resources.len(), 4);
    let validation = file::validate_text(&capture);
    assert!(validation.contains("api Metal"), "{validation}");
    assert!(validation.contains("valid "), "{validation}");
    let summary = file::summary(&capture);
    assert!(summary.contains("frame 1 commands 3"), "{summary}");
    assert!(summary.contains("resources 4"), "{summary}");
    let mut capture = capture;
    let error = capture
        .override_start_content(1, id(4), vec![0; 1024])
        .unwrap_err();
    assert!(
        error.to_string().contains("acceleration structure"),
        "{error}"
    );
    let error = capture
        .override_event_content(1, 1, id(4), vec![0; 1024])
        .unwrap_err();
    assert!(
        error.to_string().contains("acceleration structure"),
        "{error}"
    );
    let mut bad = acceleration_records();
    if let md::Record::Commands { commands, .. } = &mut bad[8]
        && let md::Command::BuildAccelerationStructure { scratch_buffer, .. } = &mut commands[1]
    {
        *scratch_buffer = id(99);
    }
    let bad_path = dir.path().join("bad.lcap");
    file::write(&bad_path, &bad).unwrap();
    let error = Capture::load(&bad_path, Verification::Complete).unwrap_err();
    assert!(
        matches!(error, file::Error::MissingObject { id, .. } if id == 99),
        "{error}"
    );
}

#[test]
fn metal_capture_rejects_invalid_motion_and_indirect_acceleration_descriptors() {
    let dir = TempDir::new("acceleration-invalid");
    let write_and_load = |name: &str, records: Vec<md::Record>| {
        let path = dir.path().join(name);
        file::write(&path, &records).unwrap();
        Capture::load(&path, Verification::Complete).unwrap_err()
    };
    let mut keyframe_mismatch = acceleration_records();
    if let Some(md::Record::Resource {
        resource: md::ResourceDesc {
            kind: md::ResourceKind::AccelerationStructure(acceleration),
            ..
        },
        ..
    }) = keyframe_mismatch
        .iter_mut()
        .find(|record| matches!(record, md::Record::Resource { id: resource_id, .. } if *resource_id == id(4)))
        && let Some(md::AccelerationStructureDescriptor::Primitive(primitive)) =
            acceleration.descriptor.as_mut()
    {
        primitive.motion_keyframe_count = 2;
    }
    let error = write_and_load("keyframes.lcap", keyframe_mismatch);
    assert!(error.to_string().contains("motion keyframes"), "{error}");

    let mut missing_motion = acceleration_records();
    for record in &mut missing_motion {
        match record {
            md::Record::Resource {
                resource:
                    md::ResourceDesc {
                        kind: md::ResourceKind::AccelerationStructure(acceleration),
                        ..
                    },
                ..
            } => {
                if let Some(md::AccelerationStructureDescriptor::Primitive(primitive)) =
                    acceleration.descriptor.as_mut()
                {
                    primitive.motion_keyframe_count = 1;
                }
            }
            md::Record::Commands { commands, .. } => {
                for command in commands {
                    if let md::Command::BuildAccelerationStructure { descriptor, .. } = command
                        && let md::AccelerationStructureDescriptor::Primitive(primitive) =
                            descriptor
                    {
                        primitive.motion_keyframe_count = 2;
                    }
                }
            }
            _ => {}
        }
    }
    let error = write_and_load("missing-buffer.lcap", missing_motion);
    assert!(error.to_string().contains("vertex buffers"), "{error}");

    let mut bad_stride = acceleration_records();
    for record in &mut bad_stride {
        if let md::Record::Commands { commands, .. } = record {
            for command in commands {
                if let md::Command::BuildAccelerationStructure { descriptor, .. } = command {
                    *descriptor =
                        md::AccelerationStructureDescriptor::Instance(md::InstanceDescriptor {
                            usage: 0,
                            form: md::InstanceDescriptorForm::Instance,
                            instance_descriptor_type: md::acceleration::INSTANCE_DESCRIPTOR_MOTION,
                            instance_descriptor_buffer: None,
                            instance_descriptor_stride: 44,
                            count: md::InstanceCount::Direct { count: 0 },
                            instanced_acceleration_structures: Vec::new(),
                            resource_structures: Default::default(),
                            motion_transforms: None,
                            transformation_matrix_layout:
                                md::acceleration::MATRIX_LAYOUT_COLUMN_MAJOR,
                        });
                }
            }
        }
    }
    let error = write_and_load("missing-motion.lcap", bad_stride);
    assert!(
        error.to_string().contains("no motion transforms"),
        "{error}"
    );
}

#[test]
fn metal_mtl4_acceleration_commands_validate_inside_compute_encoder() {
    let dir = TempDir::new("mtl4-acceleration");
    let path = dir.path().join("metal.lcap");
    let mut records = acceleration_records();
    if let Some(md::Record::Commands { commands, .. }) = records
        .iter_mut()
        .find(|record| matches!(record, md::Record::Commands { .. }))
    {
        commands[0] = md::Command::BeginCompute;
        commands.insert(
            2,
            md::Command::WriteCompactedAccelerationStructureSize {
                acceleration_structure: id(4),
                buffer: id(3),
                offset: 16,
                size_data_type: None,
            },
        );
        commands.insert(
            3,
            md::Command::CopyAccelerationStructure {
                source: id(4),
                destination: id(5),
            },
        );
    }
    records.insert(
        6,
        md::Record::Resource {
            id: id(5),
            created: 1,
            resource: md::ResourceDesc {
                name: "compact".to_owned(),
                kind: md::ResourceKind::AccelerationStructure(md::AccelerationStructureDesc {
                    size: 512,
                    descriptor: None,
                }),
            },
        },
    );
    file::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let frame = &capture.frames[&1];
    assert_eq!(frame.commands.first(), Some(&md::Command::BeginCompute));
    assert!(matches!(
        frame.commands.get(2),
        Some(md::Command::WriteCompactedAccelerationStructureSize { .. })
    ));
    assert!(file::summary(&capture).contains("frame 1 commands 5"));
}

#[test]
fn metal_capture_validates_indirect_command_buffers() {
    let dir = TempDir::new("indirect");
    let path = dir.path().join("capture.lcap");
    file::write(&path, &indirect_capture_records()).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let frame = &capture.frames[&1];
    assert_eq!(frame.commands.len(), 4);
    assert_eq!(frame.indirect_commands[&id(2)].len(), 1);
    assert_eq!(frame.indirect_commands[&id(2)][0].len(), 3);
    let summary = file::summary(&capture);
    assert!(summary.contains("resources 4"));

    let mut mixed = indirect_capture_records();
    for record in &mut mixed {
        if let md::Record::IndirectCommands { slots, .. } = record {
            slots[0].push(md::IndirectCommand::Compute(
                md::IndirectComputeCommand::SetBarrier,
            ));
            break;
        }
    }
    let path = dir.path().join("mixed.lcap");
    file::write(&path, &mixed).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(error.to_string().contains("mixes render and compute"));

    let mut overflow = indirect_capture_records();
    for record in &mut overflow {
        if let md::Record::Commands { commands, .. } = record
            && let Some(md::Command::ExecuteIndirect { range, .. }) = commands
                .iter_mut()
                .find(|command| matches!(command, md::Command::ExecuteIndirect { .. }))
        {
            *range = md::IndirectRange::Range {
                location: 2,
                length: 4,
            };
        }
    }
    let path = dir.path().join("overflow.lcap");
    file::write(&path, &overflow).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(error.to_string().contains("exceeds"));

    let mut outside = indirect_capture_records();
    outside.push(md::Record::Content {
        frame: 1,
        stage: ContentStage::End,
        resource: id(2),
        data: Vec::new(),
    });
    let path = dir.path().join("icb-content.lcap");
    file::write(&path, &outside).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(error.to_string().contains("indirect command buffer"));
}

#[test]
fn metal_capture_validates_indirect_command_buffer_argument_binding() {
    let dir = TempDir::new("indirect-binding");
    let mut records = indirect_capture_records();
    records.push(md::Record::ArgumentTable {
        id: id(80),
        desc: md::ArgumentTableDesc {
            max_buffer_bind_count: 1,
            max_texture_bind_count: 0,
            max_sampler_state_bind_count: 0,
            initialize_bindings: true,
            support_attribute_strides: false,
        },
    });
    for record in &mut records {
        if let md::Record::Commands { commands, .. } = record {
            commands.insert(
                1,
                md::Command::SetArgumentTableState {
                    table: id(80),
                    state: md::ArgumentTableState {
                        buffers: vec![(0, md::ArgumentBufferBinding::Resource { resource: id(2) })],
                        textures: Vec::new(),
                        samplers: Vec::new(),
                    },
                },
            );
            break;
        }
    }
    let path = dir.path().join("binding.lcap");
    file::write(&path, &records).unwrap();
    Capture::load(&path, Verification::Complete).unwrap();
}

#[test]
fn metal_capture_validates_patch_and_mesh_indirect_commands() {
    let dir = TempDir::new("indirect-patches");
    let path = dir.path().join("capture.lcap");
    let mut records = indirect_capture_records();
    for record in &mut records {
        if let md::Record::IndirectCommands { slots, .. } = record {
            slots[0].extend([
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetVertexBufferStride {
                    index: 0,
                    resource: Some(id(1)),
                    offset: 0,
                    attribute_stride: 16,
                }),
                md::IndirectCommand::Render(md::IndirectRenderCommand::DrawPatches(
                    md::PatchDrawArguments {
                        control_points: 3,
                        patch_start: 0,
                        patch_count: 1,
                        patch_index_buffer: Some(id(4)),
                        patch_index_buffer_offset: 0,
                        instance_count: 1,
                        base_instance: 0,
                        tessellation_factor_buffer: id(1),
                        tessellation_factor_buffer_offset: 0,
                        tessellation_factor_buffer_instance_stride: 16,
                    },
                )),
                md::IndirectCommand::Render(md::IndirectRenderCommand::DrawIndexedPatches(
                    md::IndexedPatchDrawArguments {
                        control_points: 3,
                        patch_start: 0,
                        patch_count: 1,
                        patch_index_buffer: None,
                        patch_index_buffer_offset: 0,
                        control_point_index_buffer: id(1),
                        control_point_index_buffer_offset: 0,
                        instance_count: 1,
                        base_instance: 0,
                        tessellation_factor_buffer: id(1),
                        tessellation_factor_buffer_offset: 0,
                        tessellation_factor_buffer_instance_stride: 16,
                    },
                )),
                md::IndirectCommand::Render(md::IndirectRenderCommand::DrawMeshThreadgroups {
                    threadgroups: [1, 1, 1],
                    threads_per_object: [1, 1, 1],
                    threads_per_mesh: [1, 1, 1],
                }),
                md::IndirectCommand::Render(md::IndirectRenderCommand::DrawMeshThreads {
                    threads: [1, 1, 1],
                    threads_per_object: [1, 1, 1],
                    threads_per_mesh: [1, 1, 1],
                }),
            ]);
            break;
        }
    }
    file::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.frames[&1].indirect_commands[&id(2)][0].len(), 8);
    let mut bad = records;
    for record in &mut bad {
        if let md::Record::IndirectCommands { slots, .. } = record {
            slots[0][4] = md::IndirectCommand::Render(md::IndirectRenderCommand::DrawPatches(
                md::PatchDrawArguments {
                    control_points: 3,
                    patch_start: 0,
                    patch_count: 1,
                    patch_index_buffer: None,
                    patch_index_buffer_offset: 0,
                    instance_count: 1,
                    base_instance: 0,
                    tessellation_factor_buffer: id(1),
                    tessellation_factor_buffer_offset: 65,
                    tessellation_factor_buffer_instance_stride: 16,
                },
            ));
            break;
        }
    }
    let path = dir.path().join("bad.lcap");
    file::write(&path, &bad).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(
        error.to_string().contains("beyond its 64-byte length"),
        "{error}"
    );
}

#[test]
fn metal_capture_overrides_validate_shaders_and_event_content() {
    let dir = TempDir::new("overrides");
    let path = dir.path().join("metal.lcap");
    file::write(&path, &records()).unwrap();
    let mut capture = Capture::load(&path, Verification::Complete).unwrap();
    let error = capture
        .override_shader_library(id(3), vec![0xff, 0xfe])
        .unwrap_err();
    assert!(error.to_string().contains("UTF-8"), "{error}");
    let source = b"vertex float4 v(uint id [[vertex_id]]) { return float4(0); }".to_vec();
    capture
        .override_shader_library(id(3), source.clone())
        .unwrap();
    assert_eq!(capture.libraries[&id(3)].data, source);
    let error = capture
        .override_shader_library(id(3), b"vertex float4 v() { return float4(1); }".to_vec())
        .unwrap_err();
    assert!(error.to_string().contains("more than once"), "{error}");
    let error = capture
        .override_shader_library(id(99), b"source".to_vec())
        .unwrap_err();
    assert!(error.to_string().contains("missing"), "{error}");

    capture
        .override_event_content(1, 5, id(1), vec![5; 8])
        .unwrap();
    assert_eq!(capture.event_edits[&(1, 5, id(1))], vec![5; 8]);
    let error = capture
        .override_event_content(1, 5, id(1), vec![5; 8])
        .unwrap_err();
    assert!(error.to_string().contains("more than once"), "{error}");
    let error = capture
        .override_event_content(1, 5, id(1), vec![5; 7])
        .unwrap_err();
    assert!(error.to_string().contains("expected 8"), "{error}");
    let error = capture
        .override_event_content(1, 9, id(1), vec![5; 8])
        .unwrap_err();
    assert!(error.to_string().contains("does not exist"), "{error}");
    let texture_size = layout::content_size(&capture.resources[&id(2)].resource).unwrap() as usize;
    capture
        .override_event_content(1, 5, id(2), vec![4; texture_size])
        .unwrap();
    let error = capture
        .override_event_content(1, 5, id(2), vec![4; texture_size - 1])
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains(&format!("expected {texture_size}")),
        "{error}"
    );
}

#[test]
fn metal_capture_rejects_corrupt_records() {
    let dir = TempDir::new("corrupt");
    let path = dir.path().join("bad-content.lcap");
    let mut bad = records();
    if let Some(md::Record::Content { data, .. }) = bad
        .iter_mut()
        .rev()
        .find(|record| matches!(record, md::Record::Content { resource, .. } if *resource == id(2)))
    {
        data.pop();
    }
    file::write(&path, &bad).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(error.to_string().contains("expected 20"));

    let path = dir.path().join("missing-resource.lcap");
    let mut missing = records();
    missing.insert(
        1,
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "duplicate".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 8,
                    options: 0,
                }),
            },
        },
    );
    file::write(&path, &missing).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(error.to_string().contains("duplicates resource 1"));
}

fn mesh_tile_records() -> Vec<md::Record> {
    let texture = texture_desc();
    vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            executable: "probe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 3,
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
                name: "image".to_owned(),
                kind: md::ResourceKind::Texture(texture),
            },
        },
        md::Record::Library {
            id: id(3),
            library: md::Library {
                source: true,
                data: b"[[object]] void o() {} [[mesh]] void m() {} fragment float4 f() { return float4(1); } kernel void t() {}".to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(4),
            function: md::Function {
                library: id(3),
                name: "o".to_owned(),
            },
        },
        md::Record::Function {
            id: id(5),
            function: md::Function {
                library: id(3),
                name: "m".to_owned(),
            },
        },
        md::Record::Function {
            id: id(6),
            function: md::Function {
                library: id(3),
                name: "f".to_owned(),
            },
        },
        md::Record::Function {
            id: id(7),
            function: md::Function {
                library: id(3),
                name: "t".to_owned(),
            },
        },
        md::Record::Sampler {
            id: id(8),
            desc: md::SamplerDesc {
                min_filter: 1,
                mag_filter: 1,
                mip_filter: 1,
                max_anisotropy: 1,
                s_address_mode: 1,
                t_address_mode: 1,
                r_address_mode: 1,
                border_color: 1,
                reduction_mode: 0,
                normalized_coordinates: true,
                lod_min_clamp: 0.0,
                lod_max_clamp: 16.0,
                lod_average: false,
                lod_bias: 0.0,
                compare_function: 0,
                support_argument_buffers: false,
            },
        },
        md::Record::RenderPipeline {
            id: id(20),
            pipeline: md::RenderPipelineDesc::Mesh(md::MeshPipelineDesc {
                object_function: Some(id(4)),
                mesh_function: Some(id(5)),
                fragment_function: Some(id(6)),
                color_attachments: vec![Some(md::ColorAttachmentDesc {
                    pixel_format: 70,
                    blending_state: 0,
                    source_rgb_blend_factor: 1,
                    destination_rgb_blend_factor: 0,
                    rgb_blend_operation: 0,
                    source_alpha_blend_factor: 1,
                    destination_alpha_blend_factor: 0,
                    alpha_blend_operation: 0,
                    write_mask: 0xf,
                })],
                depth_attachment_format: None,
                stencil_attachment_format: None,
                sample_count: 1,
                alpha_to_coverage_enabled: false,
                alpha_to_one_enabled: false,
                rasterization_enabled: true,
                support_indirect_command_buffers: false,
                color_attachment_mapping_state: 0,
                payload_memory_length: 64,
                max_total_threads_per_object_threadgroup: 32,
                max_total_threads_per_mesh_threadgroup: 64,
                max_total_threadgroups_per_mesh_grid: 1024,
                object_threadgroup_size_is_multiple_of_thread_execution_width: false,
                mesh_threadgroup_size_is_multiple_of_thread_execution_width: false,
                required_threads_per_object_threadgroup: [0, 0, 0],
                required_threads_per_mesh_threadgroup: [0, 0, 0],
            }),
        },
        md::Record::RenderPipeline {
            id: id(21),
            pipeline: md::RenderPipelineDesc::Tile(md::TilePipelineDesc {
                tile_function: id(7),
                color_attachments: vec![Some(70)],
                sample_count: 1,
                threadgroup_size_matches_tile_size: false,
                max_total_threads_per_threadgroup: 256,
                required_threads_per_threadgroup: [0, 0, 0],
            }),
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginRenderPass(md::RenderPassDesc {
                    color_attachments: vec![Some(md::RenderPassAttachment {
                        texture: id(2),
                        level: 0,
                        slice: 0,
                        depth_plane: 0,
                        load_action: 2,
                        store_action: 1,
                        clear_color: [0.0; 4],
                        clear_depth: 0.0,
                        clear_stencil: 0,
                        resolve_texture: None,
                        resolve_level: 0,
                        resolve_slice: 0,
                        resolve_depth_plane: 0,
                    })],
                    depth_attachment: None,
                    stencil_attachment: None,
                    render_target_width: 2,
                    render_target_height: 2,
                    render_target_array_length: 0,
                    default_raster_sample_count: 0,
                    visibility_result_buffer: None,
                    encoder_options: 0,
                    support_color_attachment_mapping: false,
                }),
                md::Command::SetRenderPipelineState(Some(id(20))),
                md::Command::SetObjectBuffer {
                    index: 1,
                    resource: Some(id(1)),
                    offset: 0,
                },
                md::Command::SetMeshBytes {
                    index: 2,
                    data: vec![1, 2, 3, 4],
                },
                md::Command::SetObjectTexture {
                    index: 0,
                    texture: Some(id(2)),
                },
                md::Command::SetMeshSampler {
                    index: 0,
                    sampler: Some(id(8)),
                },
                md::Command::SetObjectThreadgroupMemoryLength {
                    length: 128,
                    index: 0,
                },
                md::Command::DrawMeshThreadgroups {
                    threadgroups: [1, 1, 1],
                    threads_per_object: [4, 1, 1],
                    threads_per_mesh: [8, 1, 1],
                },
                md::Command::SetRenderPipelineState(Some(id(21))),
                md::Command::SetTileBuffer {
                    index: 0,
                    resource: Some(id(1)),
                    offset: 0,
                },
                md::Command::SetTileSampler {
                    index: 0,
                    sampler: Some(id(8)),
                },
                md::Command::SetRenderThreadgroupMemoryLength {
                    length: 64,
                    offset: 0,
                    index: 0,
                },
                md::Command::DispatchThreadsPerTile {
                    threads_per_tile: [4, 4, 1],
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::Present {
            frame: 1,
            texture: id(2),
        },
        md::Record::FrameEnd(1),
    ]
}

#[test]
fn metal_mesh_and_tile_capture_validates_and_rejects_invalid_bindings() {
    let dir = TempDir::new("mesh-tile");
    let path = dir.path().join("mesh-tile.lcap");
    let records = mesh_tile_records();
    file::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.render_pipelines.len(), 2);

    let mut invalid = records.clone();
    for record in &mut invalid {
        if let md::Record::Commands { commands, .. } = record {
            for command in commands {
                if let md::Command::SetTileBuffer { offset, .. } = command {
                    *offset = 128;
                }
            }
        }
    }
    let bad_path = dir.path().join("bad.lcap");
    file::write(&bad_path, &invalid).unwrap();
    assert!(matches!(
        Capture::load(&bad_path, Verification::Complete),
        Err(file::Error::Metal(message)) if message.contains("binds buffer")
    ));
}

fn linked_function_records() -> Vec<md::Record> {
    let mut records = records();
    records.extend([
        md::Record::Function {
            id: id(30),
            function: md::Function {
                library: id(3),
                name: "v".to_owned(),
            },
        },
        md::Record::FunctionDescriptor {
            id: id(30),
            descriptor: md::FunctionDescriptor::Specialized {
                base: id(4),
                name: Some("fast".to_owned()),
                constants: vec![md::FunctionConstant {
                    location: md::FunctionConstantLocation::Index(1),
                    data_type: 6,
                    data: vec![7; 16],
                }],
            },
        },
        md::Record::Function {
            id: id(31),
            function: md::Function {
                library: id(3),
                name: "stitched".to_owned(),
            },
        },
        md::Record::FunctionDescriptor {
            id: id(31),
            descriptor: md::FunctionDescriptor::Stitched {
                functions: vec![id(4), id(30)],
                graph: md::FunctionGraph {
                    function_name: "stitched".to_owned(),
                    nodes: vec![md::FunctionNode {
                        name: "v".to_owned(),
                        arguments: vec![md::FunctionNodeArgument::Input(0)],
                        control_dependencies: Vec::new(),
                    }],
                    output_node: Some(0),
                    attributes: vec![md::FunctionAttribute::AlwaysInline],
                },
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(5),
            linking: md::PipelineLinkingDesc::DynamicRender {
                vertex: None,
                fragment: None,
                tile: None,
                object: None,
                mesh: None,
                vertex_static: Some(Box::new(md::StageStaticLinking {
                    function_descriptors: vec![id(30)],
                    private_function_descriptors: vec![id(31)],
                    groups: vec![md::FunctionGroup {
                        name: "helpers".to_owned(),
                        functions: vec![id(30), id(31)],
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
    ]);
    records
}

fn dynamic_and_specialization_records() -> Vec<md::Record> {
    let mut records = linked_function_records();
    for record in &mut records {
        match record {
            md::Record::Library {
                id: library_id,
                library,
            } if *library_id == id(3) => {
                library.dynamic_libraries = vec![id(60)];
            }
            md::Record::PipelineLinking {
                pipeline,
                linking: md::PipelineLinkingDesc::DynamicRender { vertex, .. },
            } if *pipeline == id(5) => {
                *vertex = Some(Box::new(md::StageLinkingDesc {
                    max_call_stack_depth: 2,
                    binary_functions: Vec::new(),
                    preloaded_libraries: vec![id(60), id(62)],
                }));
            }
            md::Record::RenderPipeline {
                id: pipeline_id,
                pipeline: md::RenderPipelineDesc::Vertex(desc),
            } if *pipeline_id == id(5) => {
                let attachment = desc.color_attachments[0].as_mut().unwrap();
                attachment.pixel_format = md::PIXEL_FORMAT_UNSPECIALIZED;
                attachment.blending_state = md::BLEND_STATE_UNSPECIALIZED;
                attachment.source_rgb_blend_factor = md::BLEND_FACTOR_UNSPECIALIZED;
                attachment.destination_rgb_blend_factor = md::BLEND_FACTOR_UNSPECIALIZED;
                attachment.rgb_blend_operation = md::BLEND_OPERATION_UNSPECIALIZED;
                attachment.source_alpha_blend_factor = md::BLEND_FACTOR_UNSPECIALIZED;
                attachment.destination_alpha_blend_factor = md::BLEND_FACTOR_UNSPECIALIZED;
                attachment.alpha_blend_operation = md::BLEND_OPERATION_UNSPECIALIZED;
                attachment.write_mask = md::WRITE_MASK_UNSPECIALIZED;
            }
            _ => {}
        }
    }
    let base = records
        .iter()
        .find_map(|record| match record {
            md::Record::RenderPipeline {
                id: pipeline_id,
                pipeline,
            } if *pipeline_id == id(5) => Some(pipeline.clone()),
            _ => None,
        })
        .unwrap();
    let specialization = md::RenderPipelineSpecialization {
        base: id(5),
        color_attachments: vec![Some(md::ColorAttachmentSpecialization {
            pixel_format: Some(70),
            blending_state: Some(md::BLEND_STATE_DISABLED),
            source_rgb_blend_factor: Some(1),
            destination_rgb_blend_factor: Some(0),
            rgb_blend_operation: Some(0),
            source_alpha_blend_factor: Some(1),
            destination_alpha_blend_factor: Some(0),
            alpha_blend_operation: Some(0),
            write_mask: Some(0xf),
        })],
    };
    let mut effective = base;
    effective.apply_specialization(&specialization);
    records.extend([
        md::Record::Library {
            id: id(61),
            library: md::Library {
                source: true,
                data: b"[[visible]] float helper() { return 1.0; }".to_vec(),
                library_type: md::LIBRARY_TYPE_DYNAMIC,
                install_name: Some("libhelper.dylib".to_owned()),
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::DynamicLibrary {
            id: id(60),
            library: md::DynamicLibrary {
                install_name: "libhelper.dylib".to_owned(),
                source: md::DynamicLibrarySource::Library(id(61)),
            },
        },
        md::Record::DynamicLibrary {
            id: id(62),
            library: md::DynamicLibrary {
                install_name: "/tmp/libbinary.dylib".to_owned(),
                source: md::DynamicLibrarySource::Binary(vec![1, 2, 3, 4]),
            },
        },
        md::Record::RenderPipeline {
            id: id(50),
            pipeline: effective,
        },
        md::Record::PipelineSpecialization {
            pipeline: id(50),
            specialization,
        },
    ]);
    records
}

#[test]
fn metal_capture_validates_dynamic_libraries_and_pipeline_specialization() {
    let dir = TempDir::new("dynamic-specialization");
    let path = dir.path().join("capture.lcap");
    let records = dynamic_and_specialization_records();
    file::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.dynamic_libraries.len(), 2);
    assert_eq!(capture.pipeline_specializations.len(), 1);
    assert_eq!(capture.libraries[&id(3)].dynamic_libraries, vec![id(60)]);
    assert!(summary_contains(&capture, "dynamicLibraries 2"));
    assert!(summary_contains(&capture, "pipelineSpecializations 1"));

    let write_and_load = |name: &str, records: Vec<md::Record>| {
        let path = dir.path().join(name);
        file::write(&path, &records).unwrap();
        Capture::load(&path, Verification::Complete).unwrap_err()
    };

    let mut missing_dynamic = dynamic_and_specialization_records();
    for record in &mut missing_dynamic {
        if let md::Record::PipelineLinking {
            linking: md::PipelineLinkingDesc::DynamicRender { vertex, .. },
            ..
        } = record
            && let Some(stage) = vertex
        {
            stage.preloaded_libraries = vec![id(99)];
        }
    }
    let error = write_and_load("missing-dynamic.lcap", missing_dynamic);
    assert!(
        matches!(error, file::Error::MissingObject { id, .. } if id == 99),
        "{error}"
    );

    let mut non_dynamic = dynamic_and_specialization_records();
    for record in &mut non_dynamic {
        if let md::Record::Library {
            id: library_id,
            library,
        } = record
            && *library_id == id(61)
        {
            library.library_type = md::LIBRARY_TYPE_EXECUTABLE;
        }
    }
    let error = write_and_load("non-dynamic.lcap", non_dynamic);
    assert!(error.to_string().contains("not dynamic"), "{error}");

    let mut library_cycle = dynamic_and_specialization_records();
    for record in &mut library_cycle {
        if let md::Record::Library {
            id: library_id,
            library,
        } = record
            && *library_id == id(61)
        {
            library.dynamic_libraries = vec![id(60)];
        }
    }
    let error = write_and_load("library-cycle.lcap", library_cycle);
    assert!(error.to_string().contains("cycle"), "{error}");

    let mut missing_base = dynamic_and_specialization_records();
    for record in &mut missing_base {
        if let md::Record::PipelineSpecialization { specialization, .. } = record {
            specialization.base = id(99);
        }
    }
    let error = write_and_load("missing-base.lcap", missing_base);
    assert!(
        matches!(error, file::Error::MissingObject { id, .. } if id == 99),
        "{error}"
    );

    let mut already_specialized = dynamic_and_specialization_records();
    for record in &mut already_specialized {
        if let md::Record::RenderPipeline {
            id: pipeline_id,
            pipeline: md::RenderPipelineDesc::Vertex(desc),
        } = record
            && *pipeline_id == id(5)
            && let Some(attachment) = desc.color_attachments[0].as_mut()
        {
            attachment.pixel_format = 70;
        }
    }
    let error = write_and_load("already-specialized.lcap", already_specialized);
    assert!(error.to_string().contains("already specialized"), "{error}");

    let mut invalid_derived = dynamic_and_specialization_records();
    for record in &mut invalid_derived {
        if let md::Record::PipelineSpecialization {
            pipeline,
            specialization,
        } = record
            && *pipeline == id(50)
        {
            specialization.base = id(50);
        }
    }
    let error = write_and_load("derived-specialized.lcap", invalid_derived);
    assert!(
        error.to_string().contains("already specialized pipeline"),
        "{error}"
    );
}

fn summary_contains(capture: &Capture, needle: &str) -> bool {
    file::summary(capture).contains(needle)
}

#[test]
fn metal_capture_validates_function_descriptors_and_static_linking() {
    let dir = TempDir::new("function-descriptors");
    let path = dir.path().join("linked.lcap");
    file::write(&path, &linked_function_records()).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.function_descriptors.len(), 2);
    let summary = file::summary(&capture);
    assert!(summary.contains("functionDescriptors 2"), "{summary}");
    let validation = file::validate_text(&capture);
    assert!(validation.contains("functionDescriptors 2"), "{validation}");

    let write_and_load = |name: &str, records: Vec<md::Record>| {
        let path = dir.path().join(name);
        file::write(&path, &records).unwrap();
        Capture::load(&path, Verification::Complete).unwrap_err()
    };

    let mut bad_constant = linked_function_records();
    for record in &mut bad_constant {
        if let md::Record::FunctionDescriptor {
            descriptor: md::FunctionDescriptor::Specialized { constants, .. },
            ..
        } = record
        {
            constants[0].data.truncate(8);
        }
    }
    let error = write_and_load("bad-constant.lcap", bad_constant);
    assert!(error.to_string().contains("expected 16"), "{error}");

    let mut bad_static = linked_function_records();
    for record in &mut bad_static {
        if let md::Record::PipelineLinking {
            linking:
                md::PipelineLinkingDesc::DynamicRender {
                    vertex_static: Some(static_linking),
                    ..
                },
            ..
        } = record
        {
            static_linking.function_descriptors = vec![id(99)];
        }
    }
    let error = write_and_load("bad-static.lcap", bad_static);
    assert!(
        matches!(error, file::Error::MissingObject { id, .. } if id == 99),
        "{error}"
    );

    let mut bad_output = linked_function_records();
    for record in &mut bad_output {
        if let md::Record::FunctionDescriptor {
            descriptor: md::FunctionDescriptor::Stitched { graph, .. },
            ..
        } = record
        {
            graph.output_node = Some(9);
        }
    }
    let error = write_and_load("bad-output.lcap", bad_output);
    assert!(error.to_string().contains("output node"), "{error}");

    let mut cycle = linked_function_records();
    for record in &mut cycle {
        if let md::Record::FunctionDescriptor {
            id: descriptor_id,
            descriptor: md::FunctionDescriptor::Stitched { functions, .. },
        } = record
            && *descriptor_id == id(31)
        {
            *functions = vec![id(31)];
        }
    }
    let error = write_and_load("cycle.lcap", cycle);
    assert!(error.to_string().contains("cycle"), "{error}");
}

fn function_table_render_pass() -> md::RenderPassDesc {
    md::RenderPassDesc {
        color_attachments: vec![Some(md::RenderPassAttachment {
            texture: id(2),
            level: 0,
            slice: 0,
            depth_plane: 0,
            load_action: 2,
            store_action: 1,
            clear_color: [0.0; 4],
            clear_depth: 0.0,
            clear_stencil: 0,
            resolve_texture: None,
            resolve_level: 0,
            resolve_slice: 0,
            resolve_depth_plane: 0,
        })],
        depth_attachment: None,
        stencil_attachment: None,
        render_target_width: 0,
        render_target_height: 0,
        render_target_array_length: 0,
        default_raster_sample_count: 0,
        visibility_result_buffer: None,
        encoder_options: 0,
        support_color_attachment_mapping: false,
    }
}

fn function_table_records() -> Vec<md::Record> {
    let mut records = records();
    for record in &mut records {
        if let md::Record::Library { library, .. } = record {
            library.compile_options = md::CompileOptions {
                language_version: Some((2 << 16) | 4),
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
            };
        }
        if let md::Record::Commands { frame: 1, commands } = record {
            commands.extend([
                md::Command::BeginRenderPass(function_table_render_pass()),
                md::Command::SetRenderPipelineState(Some(id(5))),
                md::Command::SetRenderAccelerationStructure {
                    stage: md::RENDER_STAGE_VERTEX,
                    index: 0,
                    acceleration_structure: Some(id(30)),
                },
                md::Command::SetRenderVisibleFunctionTable {
                    stage: md::RENDER_STAGE_FRAGMENT,
                    index: 1,
                    table: Some(id(31)),
                },
                md::Command::SetRenderIntersectionFunctionTable {
                    stage: md::RENDER_STAGE_TILE,
                    index: 2,
                    table: Some(id(32)),
                },
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 3,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::EndEncoding,
                md::Command::BeginCompute,
                md::Command::SetComputePipelineState(Some(id(33))),
                md::Command::SetComputeAccelerationStructure {
                    index: 0,
                    acceleration_structure: Some(id(30)),
                },
                md::Command::SetComputeVisibleFunctionTable {
                    index: 1,
                    table: Some(id(31)),
                },
                md::Command::SetComputeIntersectionFunctionTable {
                    index: 2,
                    table: Some(id(32)),
                },
                md::Command::DispatchThreadgroups {
                    groups: [1, 1, 1],
                    threads_per_threadgroup: [1, 1, 1],
                },
                md::Command::EndEncoding,
            ]);
        }
    }
    records.extend([
        md::Record::Resource {
            id: id(30),
            created: 1,
            resource: md::ResourceDesc {
                name: "acceleration".to_owned(),
                kind: md::ResourceKind::AccelerationStructure(md::AccelerationStructureDesc {
                    size: 256,
                    descriptor: None,
                }),
            },
        },
        md::Record::Resource {
            id: id(31),
            created: 1,
            resource: md::ResourceDesc {
                name: "visible".to_owned(),
                kind: md::ResourceKind::VisibleFunctionTable(md::FunctionTableDesc {
                    pipeline: id(5),
                    stage: md::RENDER_STAGE_VERTEX,
                    function_count: 2,
                }),
            },
        },
        md::Record::Resource {
            id: id(32),
            created: 1,
            resource: md::ResourceDesc {
                name: "intersection".to_owned(),
                kind: md::ResourceKind::IntersectionFunctionTable(md::FunctionTableDesc {
                    pipeline: id(5),
                    stage: md::RENDER_STAGE_FRAGMENT,
                    function_count: 2,
                }),
            },
        },
        md::Record::ComputePipeline {
            id: id(33),
            desc: md::ComputePipelineDesc { function: id(4) },
        },
        md::Record::FunctionHandle {
            id: id(34),
            handle: md::FunctionHandle::RenderPipelineName {
                pipeline: id(5),
                name: "v".to_owned(),
                stage: md::RENDER_STAGE_VERTEX,
            },
        },
        md::Record::FunctionHandle {
            id: id(35),
            handle: md::FunctionHandle::ComputePipelineName {
                pipeline: id(33),
                name: "v".to_owned(),
            },
        },
        md::Record::FunctionTableState {
            frame: 1,
            table: id(31),
            state: md::FunctionTableState::Visible {
                functions: [(0, Some(id(34))), (1, None)].into_iter().collect(),
            },
        },
        md::Record::FunctionTableState {
            frame: 1,
            table: id(32),
            state: md::FunctionTableState::Intersection {
                functions: [(0, Some(id(34))), (1, None)].into_iter().collect(),
                buffers: [(
                    0,
                    md::FunctionBufferBinding {
                        buffer: Some(id(1)),
                        offset: 0,
                    },
                )]
                .into_iter()
                .collect(),
                visible_function_tables: [(0, Some(id(31)))].into_iter().collect(),
                opaque_triangles: [(0, 1)].into_iter().collect(),
                opaque_curves: [(1, 2)].into_iter().collect(),
            },
        },
    ]);
    records
}

#[test]
fn metal_capture_validates_compile_options_and_function_tables() {
    let dir = TempDir::new("function-tables");
    let path = dir.path().join("tables.lcap");
    file::write(&path, &function_table_records()).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.function_handles.len(), 2);
    assert_eq!(capture.frames[&1].function_tables.len(), 2);
    assert_eq!(
        capture.libraries[&id(3)]
            .compile_options
            .preprocessor_macros
            .len(),
        2
    );
    let write_and_load = |name: &str, records: Vec<md::Record>| {
        let path = dir.path().join(name);
        file::write(&path, &records).unwrap();
        Capture::load(&path, Verification::Complete).unwrap_err()
    };

    let mut bad_name = function_table_records();
    for record in &mut bad_name {
        if let md::Record::Library { library, .. } = record {
            library.compile_options.preprocessor_macros[0].name = "bad name".to_owned();
        }
    }
    let error = write_and_load("bad-name.lcap", bad_name);
    assert!(
        error.to_string().contains("invalid preprocessor macro"),
        "{error}"
    );

    let mut duplicate = function_table_records();
    for record in &mut duplicate {
        if let md::Record::Library { library, .. } = record {
            library.compile_options.preprocessor_macros[1].name = "FEATURE".to_owned();
        }
    }
    let error = write_and_load("duplicate.lcap", duplicate);
    assert!(error.to_string().contains("more than once"), "{error}");

    let mut old_version = function_table_records();
    for record in &mut old_version {
        if let md::Record::Library { library, .. } = record {
            library.compile_options.language_version = Some((1 << 16) | 10);
        }
    }
    let error = write_and_load("old-version.lcap", old_version);
    assert!(
        error.to_string().contains("invalid language version"),
        "{error}"
    );

    let mut missing_handle = function_table_records();
    for record in &mut missing_handle {
        if let md::Record::FunctionTableState {
            state: md::FunctionTableState::Visible { functions },
            ..
        } = record
        {
            functions.insert(1, Some(id(99)));
        }
    }
    let error = write_and_load("missing-handle.lcap", missing_handle);
    assert!(
        matches!(error, file::Error::MissingObject { id, .. } if id == 99),
        "{error}"
    );

    let mut slot_overflow = function_table_records();
    for record in &mut slot_overflow {
        if let md::Record::FunctionTableState {
            state: md::FunctionTableState::Visible { functions },
            ..
        } = record
        {
            functions.insert(2, None);
        }
    }
    let error = write_and_load("slot-overflow.lcap", slot_overflow);
    assert!(error.to_string().contains("beyond its 2 slots"), "{error}");

    let mut wrong_kind = function_table_records();
    for record in &mut wrong_kind {
        if let md::Record::Commands { commands, .. } = record {
            for command in commands {
                if let md::Command::SetRenderVisibleFunctionTable { table, .. } = command {
                    *table = Some(id(32));
                }
            }
        }
    }
    let error = write_and_load("wrong-kind.lcap", wrong_kind);
    assert!(error.to_string().contains("wrong kind"), "{error}");
}

#[test]
fn metal_capture_validates_render_encoder_options_and_metadata_libraries() {
    let dir = TempDir::new("encoder-options");
    let mut invalid = records();
    for record in &mut invalid {
        if let md::Record::Commands { commands, .. } = record {
            for command in commands {
                if let md::Command::BeginRenderPass(desc) = command {
                    desc.encoder_options = 4;
                }
            }
        }
    }
    let path = dir.path().join("unknown-options.lcap");
    file::write(&path, &invalid).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(
        error.to_string().contains("unknown encoder options"),
        "{error}"
    );

    let mut metadata_only = records();
    for record in &mut metadata_only {
        if let md::Record::Library { library, .. } = record {
            library.source = false;
            library.data.clear();
        }
    }
    let path = dir.path().join("metadata-only.lcap");
    file::write(&path, &metadata_only).unwrap();
    let mut capture = Capture::load(&path, Verification::Complete).unwrap();
    assert!(capture.libraries[&id(3)].metadata_only());
    capture
        .override_shader_library(id(3), vec![1, 2, 3, 4])
        .unwrap();
    assert!(!capture.libraries[&id(3)].metadata_only());
    assert_eq!(capture.libraries[&id(3)].data, vec![1, 2, 3, 4]);
}

fn machine_learning_records() -> Vec<md::Record> {
    vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            executable: "probe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 3,
        }),
        md::Record::Resource {
            id: id(1),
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
        md::Record::Resource {
            id: id(2),
            created: 1,
            resource: md::ResourceDesc {
                name: "placed".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 64,
                    options: 0,
                }),
            },
        },
        md::Record::HeapPlacement {
            resource: id(2),
            heap: id(1),
            offset: Some(512),
        },
        md::Record::Resource {
            id: id(3),
            created: 1,
            resource: md::ResourceDesc {
                name: "input".to_owned(),
                kind: md::ResourceKind::Tensor(md::TensorDesc {
                    dimensions: vec![4, 2],
                    strides: None,
                    data_type: md::TENSOR_DATA_TYPE_FLOAT16,
                    usage: md::TENSOR_USAGE_COMPUTE | md::TENSOR_USAGE_MACHINE_LEARNING,
                    resource_options: 0,
                    buffer: None,
                }),
            },
        },
        md::Record::Resource {
            id: id(4),
            created: 1,
            resource: md::ResourceDesc {
                name: "output".to_owned(),
                kind: md::ResourceKind::Tensor(md::TensorDesc {
                    dimensions: vec![2, 4],
                    strides: None,
                    data_type: md::TENSOR_DATA_TYPE_FLOAT16,
                    usage: md::TENSOR_USAGE_COMPUTE | md::TENSOR_USAGE_MACHINE_LEARNING,
                    resource_options: 0,
                    buffer: Some(md::TensorBuffer {
                        buffer: id(2),
                        offset: 16,
                    }),
                }),
            },
        },
        md::Record::Library {
            id: id(5),
            library: md::Library {
                source: true,
                data: b"kernel void ml() {}".to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(6),
            function: md::Function {
                library: id(5),
                name: "ml".to_owned(),
            },
        },
        md::Record::MachineLearningPipeline {
            id: id(7),
            desc: md::MachineLearningPipelineDesc {
                function: id(6),
                input_dimensions: vec![md::TensorInputDimensions {
                    buffer_index: 0,
                    dimensions: vec![4, 2],
                }],
                bindings: vec![
                    md::MachineLearningBinding {
                        name: "input".to_owned(),
                        index: 0,
                        binding_type: md::BINDING_TYPE_TENSOR,
                        access: 0,
                        tensor_data_type: Some(md::TENSOR_DATA_TYPE_FLOAT16),
                        dimensions: Some(vec![4, 2]),
                    },
                    md::MachineLearningBinding {
                        name: "output".to_owned(),
                        index: 1,
                        binding_type: md::BINDING_TYPE_TENSOR,
                        access: 2,
                        tensor_data_type: Some(md::TENSOR_DATA_TYPE_FLOAT16),
                        dimensions: Some(vec![2, 4]),
                    },
                ],
                intermediates_heap_size: 2048,
            },
        },
        md::Record::ArgumentTable {
            id: id(8),
            desc: md::ArgumentTableDesc {
                max_buffer_bind_count: 4,
                max_texture_bind_count: 4,
                max_sampler_state_bind_count: 2,
                initialize_bindings: true,
                support_attribute_strides: false,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginMachineLearning,
                md::Command::SetMachineLearningPipelineState(Some(id(7))),
                md::Command::SetMachineLearningArgumentTable(Some(id(8))),
                md::Command::SetArgumentTableState {
                    table: id(8),
                    state: md::ArgumentTableState {
                        buffers: vec![
                            (0, md::ArgumentBufferBinding::Resource { resource: id(3) }),
                            (1, md::ArgumentBufferBinding::Resource { resource: id(4) }),
                        ],
                        textures: Vec::new(),
                        samplers: Vec::new(),
                    },
                },
                md::Command::DispatchNetwork {
                    intermediates_heap: id(1),
                },
                md::Command::EndEncoding,
                md::Command::BeginCompute,
                md::Command::CopyTensor {
                    source: id(3),
                    source_origin: vec![0, 0],
                    source_dimensions: vec![4, 2],
                    destination: id(4),
                    destination_origin: vec![0, 0],
                    destination_dimensions: vec![2, 4],
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(3),
            data: (0..16).collect(),
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(4),
            data: (16..32).collect(),
        },
    ]
}

#[test]
fn metal_capture_validates_tensor_heap_and_machine_learning_commands() {
    let dir = TempDir::new("machine-learning");
    let path = dir.path().join("machine-learning.lcap");
    file::write(&path, &machine_learning_records()).unwrap();
    let mut capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.machine_learning_pipelines.len(), 1);
    assert_eq!(capture.heap_placements.len(), 1);
    let summary = file::summary(&capture);
    assert!(summary.contains("machineLearningPipelines 1"), "{summary}");
    assert!(summary.contains("heapPlacements 1"), "{summary}");
    assert!(summary.contains("frame 1 commands 9"), "{summary}");
    let validation = file::validate_text(&capture);
    assert!(
        validation.contains("machineLearningPipelines 1"),
        "{validation}"
    );
    let tensor_size = layout::content_size(&capture.resources[&id(3)].resource).unwrap();
    assert_eq!(tensor_size, 16);
    capture
        .override_event_content(1, 5, id(3), vec![7; 16])
        .unwrap();
    let error = capture
        .override_event_content(1, 5, id(3), vec![7; 15])
        .unwrap_err();
    assert!(error.to_string().contains("expected 16"), "{error}");
    let error = capture
        .override_start_content(1, id(1), vec![0; 4])
        .unwrap_err();
    assert!(error.to_string().contains("heap"), "{error}");

    let write_and_load = |name: &str, records: Vec<md::Record>| {
        let path = dir.path().join(name);
        file::write(&path, &records).unwrap();
        Capture::load(&path, Verification::Complete).unwrap_err()
    };

    let mut bad_stride = machine_learning_records();
    for record in &mut bad_stride {
        if let md::Record::Resource {
            resource:
                md::ResourceDesc {
                    kind: md::ResourceKind::Tensor(tensor),
                    ..
                },
            ..
        } = record
            && tensor.dimensions == [4, 2]
        {
            tensor.strides = Some(vec![2, 8]);
        }
    }
    let error = write_and_load("bad-stride.lcap", bad_stride);
    assert!(error.to_string().contains("innermost stride"), "{error}");

    let mut bad_placement = machine_learning_records();
    for record in &mut bad_placement {
        if let md::Record::HeapPlacement { offset, .. } = record {
            *offset = Some(4090);
        }
    }
    let error = write_and_load("bad-placement.lcap", bad_placement);
    assert!(error.to_string().contains("exceeds heap"), "{error}");

    let mut bad_heap_type = machine_learning_records();
    for record in &mut bad_heap_type {
        if let md::Record::Resource {
            resource:
                md::ResourceDesc {
                    kind: md::ResourceKind::Heap(heap),
                    ..
                },
            ..
        } = record
        {
            heap.heap_type = 0;
        }
    }
    let error = write_and_load("bad-heap-type.lcap", bad_heap_type);
    assert!(error.to_string().contains("placement heap"), "{error}");

    let mut bad_binding = machine_learning_records();
    for record in &mut bad_binding {
        if let md::Record::MachineLearningPipeline { desc, .. } = record {
            desc.bindings[0].tensor_data_type = None;
        }
    }
    let error = write_and_load("bad-binding.lcap", bad_binding);
    assert!(error.to_string().contains("no data type"), "{error}");

    let mut bad_copy = machine_learning_records();
    for record in &mut bad_copy {
        if let md::Record::Commands { commands, .. } = record {
            for command in commands {
                if let md::Command::CopyTensor {
                    source_dimensions, ..
                } = command
                {
                    *source_dimensions = vec![4, 3];
                }
            }
        }
    }
    let error = write_and_load("bad-copy.lcap", bad_copy);
    assert!(error.to_string().contains("exceeds tensor"), "{error}");

    let mut heap_content = machine_learning_records();
    heap_content.push(md::Record::Content {
        frame: 1,
        stage: ContentStage::End,
        resource: id(1),
        data: vec![0; 4],
    });
    let error = write_and_load("heap-content.lcap", heap_content);
    assert!(error.to_string().contains("carries no content"), "{error}");
}

#[test]
fn metal_capture_validates_texture_copy_commands_and_residency_lifecycle() {
    let dir = TempDir::new("texture-copy");
    let mut records = records();
    for record in &mut records {
        if let md::Record::Commands { commands, .. } = record {
            *commands = vec![
                md::Command::BeginBlit,
                md::Command::CopyTextureToTexture {
                    source: id(2),
                    source_slice: 0,
                    source_level: 0,
                    source_origin: [0, 0, 0],
                    source_size: [1, 1, 1],
                    destination: id(2),
                    destination_slice: 0,
                    destination_level: 1,
                    destination_origin: [0, 0, 0],
                },
                md::Command::CopyTextureToBuffer {
                    source: id(2),
                    source_slice: 0,
                    source_level: 0,
                    source_origin: [0, 0, 0],
                    source_size: [1, 1, 1],
                    destination: id(1),
                    destination_offset: 0,
                    destination_bytes_per_row: 4,
                    destination_bytes_per_image: 0,
                    options: 1,
                },
                md::Command::CopyBufferToTexture {
                    source: id(1),
                    source_offset: 0,
                    source_bytes_per_row: 4,
                    source_bytes_per_image: 0,
                    source_size: [1, 1, 1],
                    destination: id(2),
                    destination_slice: 0,
                    destination_level: 1,
                    destination_origin: [0, 0, 0],
                    options: 2,
                },
                md::Command::CopyTextureWhole {
                    source: id(2),
                    destination: id(2),
                },
                md::Command::CopyTextureSlices {
                    source: id(2),
                    source_slice: 0,
                    source_level: 0,
                    destination: id(2),
                    destination_slice: 0,
                    destination_level: 0,
                    slice_count: 1,
                    level_count: 2,
                },
                md::Command::GenerateMipmaps { texture: id(2) },
                md::Command::PushDebugGroup {
                    label: "copy".to_owned(),
                },
                md::Command::PopDebugGroup,
                md::Command::EndEncoding,
            ];
        }
    }
    let path = dir.path().join("texture-copy.lcap");
    file::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let summary = file::summary(&capture);
    assert!(
        summary.contains(
            "residencySet 203 capacity 4 resources 2 committed true requested true attached true"
        ),
        "{summary}"
    );
    let validation = file::validate_text(&capture);
    assert!(
        validation.contains(
            "residencySet 203 capacity 4 resources 2 committed true requested true attached true"
        ),
        "{validation}"
    );

    let write_and_load = |name: &str, records: Vec<md::Record>| {
        let path = dir.path().join(name);
        file::write(&path, &records).unwrap();
        Capture::load(&path, Verification::Complete).unwrap_err()
    };
    let mut out_of_range = records.clone();
    for record in &mut out_of_range {
        if let md::Record::Commands { commands, .. } = record {
            for command in commands {
                if let md::Command::CopyTextureToBuffer {
                    destination_bytes_per_row,
                    ..
                } = command
                {
                    *destination_bytes_per_row = 16;
                }
            }
        }
    }
    let error = write_and_load("out-of-range.lcap", out_of_range);
    assert!(error.to_string().contains("exceeds buffer"), "{error}");

    let mut bad_level = records;
    for record in &mut bad_level {
        if let md::Record::Commands { commands, .. } = record {
            for command in commands {
                if let md::Command::GenerateMipmaps { .. } = command {
                    *command = md::Command::CopyTextureSlices {
                        source: id(2),
                        source_slice: 0,
                        source_level: 1,
                        destination: id(2),
                        destination_slice: 0,
                        destination_level: 0,
                        slice_count: 1,
                        level_count: 2,
                    };
                }
            }
        }
    }
    let error = write_and_load("bad-level.lcap", bad_level);
    assert!(error.to_string().contains("levels 1+2 exceed 2"), "{error}");
}

#[test]
fn metal_capture_file_resolves_subresource_fragments_and_saves_storage() {
    let dir = TempDir::new("subresource-fragments");
    let texture = md::TextureDesc {
        width: 16,
        height: 16,
        mipmap_level_count: 2,
        ..texture_desc()
    };
    let size = layout::content_size(&md::ResourceDesc {
        name: "partial".to_owned(),
        kind: md::ResourceKind::Texture(texture),
    })
    .unwrap() as usize;
    let first_mip = 1024usize;
    let tail = size - first_mip;
    let baseline = vec![7u8; size];
    let changed_start = vec![9u8; tail];
    let changed_end = vec![8u8; tail];
    let resource = id(30);
    let prepare = |fragmented: bool| {
        let mut records = records();
        records.push(md::Record::Resource {
            id: resource,
            created: 1,
            resource: md::ResourceDesc {
                name: "partial".to_owned(),
                kind: md::ResourceKind::Texture(texture),
            },
        });
        records.push(md::Record::FrameBegin(2));
        records.push(md::Record::FrameEnd(2));
        records.push(md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource,
            data: baseline.clone(),
        });
        if fragmented {
            records.push(md::Record::ContentPartReuse(
                lampas_model::ContentPartReuse {
                    frame: 2,
                    stage: ContentStage::Start,
                    resource,
                    offset: 0,
                    len: first_mip as u64,
                    total: size as u64,
                    source: lampas_model::ContentSource::new(1, ContentStage::Start),
                },
            ));
            records.push(md::Record::ContentPart {
                frame: 2,
                stage: ContentStage::Start,
                resource,
                offset: first_mip as u64,
                total: size as u64,
                data: changed_start.clone(),
            });
            records.push(md::Record::ContentPartReuse(
                lampas_model::ContentPartReuse {
                    frame: 2,
                    stage: ContentStage::End,
                    resource,
                    offset: 0,
                    len: first_mip as u64,
                    total: size as u64,
                    source: lampas_model::ContentSource::new(2, ContentStage::Start),
                },
            ));
            records.push(md::Record::ContentPart {
                frame: 2,
                stage: ContentStage::End,
                resource,
                offset: first_mip as u64,
                total: size as u64,
                data: changed_end.clone(),
            });
        } else {
            let mut start = baseline[..first_mip].to_vec();
            start.extend_from_slice(&changed_start);
            let mut end = baseline[..first_mip].to_vec();
            end.extend_from_slice(&changed_end);
            records.push(md::Record::Content {
                frame: 2,
                stage: ContentStage::Start,
                resource,
                data: start,
            });
            records.push(md::Record::Content {
                frame: 2,
                stage: ContentStage::End,
                resource,
                data: end,
            });
        }
        records
    };
    let fragment_path = dir.path().join("subresource-fragments.lcap");
    let fragment_written = file::write(&fragment_path, &prepare(true)).unwrap();
    let capture = Capture::load(&fragment_path, Verification::Complete).unwrap();
    let start = capture.content(2, resource, ContentStage::Start).unwrap();
    assert_eq!(&start[..first_mip], &baseline[..first_mip]);
    assert_eq!(&start[first_mip..], changed_start.as_slice());
    let end = capture.content(2, resource, ContentStage::End).unwrap();
    assert_eq!(&end[..first_mip], &baseline[..first_mip]);
    assert_eq!(&end[first_mip..], changed_end.as_slice());
    assert!(
        capture
            .content_part_reuses
            .contains_key(&(2, resource, ContentStage::Start))
    );
    assert!(
        capture
            .content_part_reuses
            .contains_key(&(2, resource, ContentStage::End))
    );
    let ranges = layout::content_ranges(&md::ResourceKind::Texture(texture)).unwrap();
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].len as usize, first_mip);
    assert_eq!(ranges[1].len as usize, tail);
    let whole_path = dir.path().join("whole-fragments.lcap");
    let whole_written = file::write(&whole_path, &prepare(false)).unwrap();
    assert!(
        fragment_written.stats.stored_bytes < whole_written.stats.stored_bytes,
        "fragmented {} bytes, whole {} bytes",
        fragment_written.stats.stored_bytes,
        whole_written.stats.stored_bytes
    );
    let mut missing = prepare(true);
    missing.retain(|record| {
        !matches!(
            record,
            md::Record::Content {
                frame: 1,
                stage: ContentStage::Start,
                resource: candidate,
                ..
            } if *candidate == resource
        )
    });
    let missing_path = dir.path().join("missing-fragment.lcap");
    file::write(&missing_path, &missing).unwrap();
    let error = Capture::load(&missing_path, Verification::Complete).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("content fragment reuse source is missing"),
        "{error}"
    );
}

#[test]
fn metal_capture_file_resolves_cross_frame_content_reuse_chains() {
    let dir = TempDir::new("cross-frame-reuse");
    let mut records = records();
    records.retain(|record| {
        !matches!(
            record,
            md::Record::Content {
                frame: 1,
                stage: ContentStage::Start,
                resource,
                ..
            } if *resource == id(1)
        )
    });
    records.push(md::Record::FrameBegin(2));
    records.push(md::Record::Present {
        frame: 2,
        texture: id(2),
    });
    records.push(md::Record::FrameEnd(2));
    records.push(md::Record::ContentReuse(lampas_model::ContentReuse {
        frame: 2,
        stage: ContentStage::Start,
        resource: id(1),
        source: lampas_model::ContentSource::new(1, ContentStage::End),
    }));
    records.push(md::Record::ContentReuse(lampas_model::ContentReuse {
        frame: 2,
        stage: ContentStage::End,
        resource: id(1),
        source: lampas_model::ContentSource::new(2, ContentStage::Start),
    }));
    let path = dir.path().join("cross-frame-reuse.lcap");
    file::write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(
        capture.content(2, id(1), ContentStage::Start),
        Some(&[1u8; 8][..])
    );
    assert_eq!(
        capture.content(2, id(1), ContentStage::End),
        Some(&[1u8; 8][..])
    );
    assert_eq!(
        capture.content_reuses_start,
        std::collections::BTreeSet::from([(2, id(1))])
    );
    assert!(capture.content_end_resources(2).contains(&id(1)));
    let stats = file::content_capture_stats(&capture);
    assert_eq!(stats.reused, 1);
    assert_eq!(stats.reused_bytes, 8);

    let mut invalid = records.clone();
    invalid.retain(|record| {
        !matches!(
            record,
            md::Record::Content {
                frame: 1,
                stage: ContentStage::End,
                resource,
                ..
            } if *resource == id(1)
        )
    });
    let path = dir.path().join("cross-frame-invalid.lcap");
    file::write(&path, &invalid).unwrap();
    let error = Capture::load(&path, Verification::Complete).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("content reuse source is missing"),
        "{error}"
    );
}
