use lampas_core::ObjectId;
use lampas_format::Verification;
use lampas_metal::file;
use lampas_metal::layout;
use lampas_model::metal as md;

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

#[test]
fn metal_event_image_tracks_the_active_render_pass_target() {
    let directory = std::env::temp_dir().join(format!(
        "lampas-query-metal-event-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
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
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "target".to_owned(),
                kind: md::ResourceKind::Texture(texture),
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginRenderPass(md::RenderPassDesc {
                    color_attachments: vec![Some(md::RenderPassAttachment {
                        texture: id(1),
                        level: 0,
                        slice: 0,
                        depth_plane: 0,
                        load_action: 2,
                        store_action: 1,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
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
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 3,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::EndEncoding,
                md::Command::BeginCompute,
                md::Command::DispatchThreads {
                    threads: [1, 1, 1],
                    threads_per_threadgroup: [1, 1, 1],
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
    ];
    file::write(&path, &records).unwrap();
    let capture = file::Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(
        lampas_query::adapter::metal::event_image(&capture, 1, 1).unwrap(),
        Some(id(1))
    );
    assert_eq!(
        lampas_query::adapter::metal::event_image(&capture, 1, 2).unwrap(),
        Some(id(1))
    );
    assert_eq!(
        lampas_query::adapter::metal::event_image(&capture, 1, 3).unwrap(),
        None
    );
    assert_eq!(
        lampas_query::adapter::metal::event_image(&capture, 1, 5).unwrap(),
        None
    );
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn metal_profile_report_renders_gpu_timestamps_by_event() {
    let directory = std::env::temp_dir().join(format!(
        "lampas-query-metal-profile-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "source".to_owned(),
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
                name: "destination".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 64,
                    options: 0,
                }),
            },
        },
        md::Record::FrameBegin(2),
        md::Record::Commands {
            frame: 2,
            commands: vec![
                md::Command::BeginRenderPass(md::RenderPassDesc {
                    color_attachments: Vec::new(),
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
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 3,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::EndEncoding,
                md::Command::BeginBlit,
                md::Command::CopyBufferToBuffer {
                    source: id(1),
                    source_offset: 0,
                    destination: id(2),
                    destination_offset: 0,
                    size: 64,
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(2),
    ];
    file::write(&path, &records).unwrap();
    let capture = file::Capture::load(&path, Verification::Complete).unwrap();
    let profile = lampas_metal::Profile {
        frame: 2,
        phases: vec![lampas_metal::ProfilePhase {
            name: "create",
            nanos: 2_000_000,
        }],
        commands: 6,
        resources: 1,
        submissions: 1,
        total_nanos: 3_000_000,
        diagnostics: Vec::new(),
        capabilities: Vec::new(),
        validation: Some(lampas_metal::ValidationReport {
            messages: Vec::new(),
            errors: 0,
        }),
        samples: Some(vec![
            lampas_model::profile::ProfileSample {
                event: 1,
                nanos: Some(100.0),
                counters: Vec::new(),
            },
            lampas_model::profile::ProfileSample {
                event: 2,
                nanos: Some(60.0),
                counters: Vec::new(),
            },
            lampas_model::profile::ProfileSample {
                event: 5,
                nanos: Some(30.0),
                counters: Vec::new(),
            },
            lampas_model::profile::ProfileSample {
                event: 6,
                nanos: None,
                counters: Vec::new(),
            },
        ]),
    };
    let text = lampas_query::adapter::metal::profile_text(&capture, 2, &profile);
    assert!(text.contains("profile frame 2"), "{text}");
    assert!(text.contains("phase create 2ms"), "{text}");
    assert!(text.contains("total 3ms"), "{text}");
    assert!(text.contains("commands 6"), "{text}");
    assert!(text.contains("resources 1"), "{text}");
    assert!(text.contains("submissions 1"), "{text}");
    assert!(text.contains("validation errors 0"), "{text}");
    assert!(
        text.contains("gpu total=130ns measured=3 spans=3"),
        "{text}"
    );
    assert!(
        text.contains(
            "1 pass 100ns 76.9% - \"begin-render-pass colors 0 depth none stencil none\""
        ),
        "{text}"
    );
    assert!(
        text.contains("2 draw 60ns 46.2% 1 \"draw primitives 3 vertex 0..3 instances 1 base 0\""),
        "{text}"
    );
    assert!(
        text.contains("5 copy 30ns 23.1% - \"copy-buffer #1@0 -> #2@0 size 64\""),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn metal_query_frame_maps_texture_view_accesses_to_their_source_texture() {
    let directory = std::env::temp_dir().join(format!(
        "lampas-query-metal-view-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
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
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "source".to_owned(),
                kind: md::ResourceKind::Texture(texture),
            },
        },
        md::Record::TextureViewPool {
            id: id(2),
            desc: md::TextureViewPoolDesc {
                resource_view_count: 2,
            },
        },
        md::Record::TextureView {
            id: id(3),
            desc: md::TextureViewDesc {
                pool: id(2),
                index: 0,
                source: md::TextureViewSource::Texture {
                    texture: id(1),
                    descriptor: None,
                },
            },
        },
        md::Record::ArgumentTable {
            id: id(4),
            desc: md::ArgumentTableDesc {
                max_buffer_bind_count: 1,
                max_texture_bind_count: 2,
                max_sampler_state_bind_count: 1,
                initialize_bindings: true,
                support_attribute_strides: false,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginCompute,
                md::Command::SetArgumentTableState {
                    table: id(4),
                    state: md::ArgumentTableState {
                        buffers: Vec::new(),
                        textures: vec![(0, Some(id(3)))],
                        samplers: Vec::new(),
                    },
                },
                md::Command::DispatchThreadgroups {
                    groups: [1, 1, 1],
                    threads_per_threadgroup: [1, 1, 1],
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
    ];
    file::write(&path, &records).unwrap();
    let capture = file::Capture::load(&path, Verification::Complete).unwrap();
    let query = lampas_query::adapter::metal::query_frame(&capture, 1);
    assert!(query.resources.contains_key(&id(1)));
    let accesses = &query.event(2).unwrap().accesses;
    assert_eq!(accesses.len(), 1);
    assert_eq!(accesses[0].resource, id(1));
    let _ = std::fs::remove_dir_all(directory);
}
