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
fn metal_profile_report_uses_the_shared_fields() {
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
        validation: Some(lampas_metal::ValidationReport {
            messages: Vec::new(),
            errors: 0,
        }),
    };
    let text = lampas_query::adapter::metal::profile_text(&profile);
    assert!(text.contains("profile frame 2"), "{text}");
    assert!(text.contains("phase create 2ms"), "{text}");
    assert!(text.contains("total 3ms"), "{text}");
    assert!(text.contains("commands 6"), "{text}");
    assert!(text.contains("resources 1"), "{text}");
    assert!(text.contains("submissions 1"), "{text}");
    assert!(text.contains("validation errors 0"), "{text}");
}
