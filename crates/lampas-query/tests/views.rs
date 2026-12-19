use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_direct3d::d3d11;
use lampas_direct3d::file as d3d12_file;
use lampas_format::Verification;
use lampas_metal::file as metal_file;
use lampas_metal::layout;
use lampas_model::direct3d as md12;
use lampas_model::direct3d11 as md11;
use lampas_model::metal as mdmetal;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-query-views-{name}-{}-{sequence}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn direct3d12_records(commands: Vec<md12::Command>) -> Vec<md12::Record> {
    vec![
        md12::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md12::Record::CaptureInfo(md12::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md12::Record::Device(md12::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md12::Record::Resource {
            id: id(1),
            created: 1,
            resource: md12::ResourceDesc {
                name: "target".to_owned(),
                heap: md12::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md12::ResourceKind::Buffer { size: 64 },
                placement: md12::ResourcePlacement::Committed,
            },
        },
        md12::Record::Resource {
            id: id(2),
            created: 1,
            resource: md12::ResourceDesc {
                name: "depth".to_owned(),
                heap: md12::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md12::ResourceKind::Buffer { size: 64 },
                placement: md12::ResourcePlacement::Committed,
            },
        },
        md12::Record::DescriptorHeap {
            id: id(8),
            heap: md12::DescriptorHeapDesc {
                heap_type: 0,
                num_descriptors: 2,
                flags: 0,
                node_mask: 0,
                gpu_start: 0,
                increment: 0,
            },
        },
        md12::Record::Descriptor {
            frame: 1,
            heap: id(8),
            index: 0,
            descriptor: md12::Descriptor::RenderTargetView {
                resource: Some(id(1)),
                desc: None,
            },
        },
        md12::Record::Descriptor {
            frame: 1,
            heap: id(8),
            index: 1,
            descriptor: md12::Descriptor::DepthStencilView {
                resource: Some(id(2)),
                desc: None,
            },
        },
        md12::Record::Queue {
            id: id(20),
            queue: md12::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md12::Record::FrameBegin(1),
        md12::Record::Submission {
            frame: 1,
            submission: md12::Submission::Execute {
                queue: id(20),
                commands,
            },
        },
        md12::Record::FrameEnd(1),
    ]
}

fn reference(heap: u32, index: u32) -> md12::DescriptorRef {
    md12::DescriptorRef {
        heap: id(heap),
        index,
    }
}

#[test]
fn direct3d12_views_cover_events_frames_and_explicit_passes() {
    let scratch = Scratch::new("d3d12");
    let path = scratch.0.join("capture.lcap");
    let records = direct3d12_records(vec![
        md12::Command::BeginRenderPass {
            render_targets: vec![md12::RenderPassRenderTarget {
                view: reference(8, 0),
                beginning: md12::RenderPassBeginningAccess::Clear(md12::ResourceClear::Color {
                    format: 28,
                    value: [0.0, 0.0, 0.0, 1.0],
                }),
                ending: md12::RenderPassEndingAccess::Preserve,
            }],
            depth_stencil: Some(md12::RenderPassDepthStencil {
                view: reference(8, 1),
                depth_beginning: md12::RenderPassBeginningAccess::Preserve,
                depth_ending: md12::RenderPassEndingAccess::Discard,
                stencil_beginning: md12::RenderPassBeginningAccess::NoAccess,
                stencil_ending: md12::RenderPassEndingAccess::NoAccess,
            }),
            flags: 0,
        },
        md12::Command::DrawInstanced {
            vertex_count_per_instance: 3,
            instance_count: 1,
            start_vertex_location: 0,
            start_instance_location: 0,
        },
        md12::Command::EndRenderPass,
        md12::Command::Dispatch { x: 1, y: 1, z: 1 },
    ]);
    d3d12_file::write(&path, &records).unwrap();
    let capture = d3d12_file::Capture::load(&path, Verification::Complete).unwrap();

    let filter = lampas_query::EventFilter::default();
    let events =
        lampas_query::adapter::direct3d::view::events_view(&capture, 1, &filter, false, Some(2));
    assert_eq!(events.frame, 1);
    assert_eq!(events.total, 4);
    assert_eq!(events.events.len(), 2);
    assert_eq!(events.events[0].id, 1);
    assert_eq!(events.events[0].kind, "render-pass");
    assert_eq!(events.events[1].kind, "draw");
    assert_eq!(events.events[1].draw.as_ref().unwrap().vertex_count, 3);
    let draws =
        lampas_query::adapter::direct3d::view::events_view(&capture, 1, &filter, true, None);
    assert_eq!(draws.total, 2);
    assert_eq!(draws.events[0].id, 2);
    assert_eq!(draws.events[1].id, 4);

    let frames = lampas_query::adapter::direct3d::view::frames_view(&capture);
    assert_eq!(frames.frames.len(), 1);
    let frame = &frames.frames[0];
    assert_eq!(frame.frame, 1);
    assert_eq!(frame.events, 4);
    assert_eq!(frame.passes, 1);
    assert_eq!(frame.draws, 1);
    assert_eq!(frame.dispatches, 1);
    assert_eq!(frame.submissions, 1);

    let passes = lampas_query::adapter::direct3d::view::passes_view(&capture, 1);
    assert_eq!(passes.frame, 1);
    assert_eq!(passes.passes.len(), 1);
    let pass = &passes.passes[0];
    assert_eq!(pass.event, 1);
    assert_eq!(pass.end_event, Some(3));
    assert_eq!(pass.kind, "render-pass");
    assert_eq!(pass.attachments.len(), 2);
    assert_eq!(pass.attachments[0].resource, 1);
    assert_eq!(pass.attachments[0].role, "color");
    assert_eq!(pass.attachments[0].load.as_deref(), Some("clear"));
    assert_eq!(pass.attachments[0].store.as_deref(), Some("preserve"));
    assert_eq!(pass.attachments[1].resource, 2);
    assert_eq!(pass.attachments[1].role, "depth-stencil");
    assert_eq!(pass.attachments[1].store.as_deref(), Some("discard"));
}

#[test]
fn direct3d12_views_derive_passes_from_render_target_bindings() {
    let scratch = Scratch::new("d3d12-derived");
    let path = scratch.0.join("capture.lcap");
    let records = direct3d12_records(vec![
        md12::Command::OMSetRenderTargets {
            render_targets: vec![reference(8, 0)],
            depth_stencil: None,
        },
        md12::Command::DrawInstanced {
            vertex_count_per_instance: 3,
            instance_count: 1,
            start_vertex_location: 0,
            start_instance_location: 0,
        },
        md12::Command::DrawInstanced {
            vertex_count_per_instance: 6,
            instance_count: 1,
            start_vertex_location: 0,
            start_instance_location: 0,
        },
    ]);
    d3d12_file::write(&path, &records).unwrap();
    let capture = d3d12_file::Capture::load(&path, Verification::Complete).unwrap();
    let passes = lampas_query::adapter::direct3d::view::passes_view(&capture, 1);
    assert_eq!(passes.passes.len(), 1);
    assert_eq!(passes.passes[0].event, 2);
    assert_eq!(passes.passes[0].end_event, Some(3));
    assert_eq!(passes.passes[0].kind, "derived");
    assert_eq!(passes.passes[0].attachments[0].resource, 1);
    assert_eq!(passes.passes[0].attachments[0].role, "color");
}

#[test]
fn direct3d11_views_derive_passes_and_summarize_frames() {
    let scratch = Scratch::new("d3d11");
    let path = scratch.0.join("capture.lcap");
    let buffer = |size: u64| {
        md11::ResourceKind::Buffer(md11::BufferDesc {
            byte_width: size as u32,
            usage: 0,
            bind_flags: 0,
            cpu_access_flags: 0,
            misc_flags: 0,
            structure_byte_stride: 0,
        })
    };
    let records = vec![
        md11::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md11::Record::Device(md11::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md11::Record::Resource {
            id: id(1),
            resource: md11::ResourceDesc {
                kind: buffer(64),
                initial: None,
            },
        },
        md11::Record::Resource {
            id: id(2),
            resource: md11::ResourceDesc {
                kind: buffer(64),
                initial: None,
            },
        },
        md11::Record::View {
            id: id(10),
            view: md11::View {
                resource: id(1),
                kind: md11::ViewKind::RenderTarget,
                desc: md11::ViewDesc::default(),
            },
        },
        md11::Record::View {
            id: id(11),
            view: md11::View {
                resource: id(2),
                kind: md11::ViewKind::RenderTarget,
                desc: md11::ViewDesc::default(),
            },
        },
        md11::Record::FrameBegin(1),
        md11::Record::Commands {
            frame: 1,
            commands: vec![
                md11::Command::SetRenderTargets {
                    render_targets: vec![Some(id(10))],
                    depth_stencil: None,
                },
                md11::Command::DrawInstanced {
                    vertex_count_per_instance: 3,
                    instance_count: 1,
                    start_vertex: 0,
                    start_instance: 0,
                },
                md11::Command::SetRenderTargets {
                    render_targets: vec![Some(id(11))],
                    depth_stencil: None,
                },
                md11::Command::DrawIndexedInstanced {
                    index_count_per_instance: 3,
                    instance_count: 1,
                    start_index: 0,
                    base_vertex: 0,
                    start_instance: 0,
                },
            ],
        },
        md11::Record::FrameEnd(1),
    ];
    d3d11::write(&path, &records).unwrap();
    let capture = d3d11::Capture::load(&path, Verification::Complete).unwrap();
    let events = lampas_query::adapter::direct3d11::events_view(
        &capture,
        1,
        &lampas_query::EventFilter::default(),
        true,
        None,
    );
    assert_eq!(events.total, 2);
    assert_eq!(events.events[0].id, 2);
    assert_eq!(events.events[0].draw.as_ref().unwrap().vertex_count, 3);
    assert_eq!(events.events[1].id, 4);
    let frames = lampas_query::adapter::direct3d11::frames_view(&capture);
    assert_eq!(frames.frames.len(), 1);
    assert_eq!(frames.frames[0].passes, 2);
    assert_eq!(frames.frames[0].draws, 2);
    let passes = lampas_query::adapter::direct3d11::passes_view(&capture, 1);
    assert_eq!(passes.passes.len(), 2);
    assert_eq!(passes.passes[0].event, 2);
    assert_eq!(passes.passes[0].end_event, Some(2));
    assert_eq!(passes.passes[0].attachments[0].resource, 1);
    assert_eq!(passes.passes[1].event, 4);
    assert_eq!(passes.passes[1].end_event, Some(4));
    assert_eq!(passes.passes[1].attachments[0].resource, 2);
}

#[test]
fn metal_views_report_render_pass_attachments_and_events() {
    let scratch = Scratch::new("metal");
    let path = scratch.0.join("capture.lcap");
    let texture = |width, height| mdmetal::TextureDesc {
        texture_type: layout::TEXTURE_TYPE_2D,
        pixel_format: 70,
        width,
        height,
        depth: 1,
        mipmap_level_count: 1,
        sample_count: 1,
        array_length: 1,
        usage: 5,
        options: 0,
    };
    let attachment = |texture: ObjectId, load_action, store_action| mdmetal::RenderPassAttachment {
        texture,
        level: 0,
        slice: 0,
        depth_plane: 0,
        load_action,
        store_action,
        clear_color: [0.0; 4],
        clear_depth: 0.0,
        clear_stencil: 0,
        resolve_texture: None,
        resolve_level: 0,
        resolve_slice: 0,
        resolve_depth_plane: 0,
    };
    let records = vec![
        mdmetal::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        mdmetal::Record::Device(mdmetal::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        mdmetal::Record::Resource {
            id: id(1),
            created: 1,
            resource: mdmetal::ResourceDesc {
                name: "target".to_owned(),
                kind: mdmetal::ResourceKind::Texture(texture(2, 2)),
            },
        },
        mdmetal::Record::Resource {
            id: id(2),
            created: 1,
            resource: mdmetal::ResourceDesc {
                name: "depth".to_owned(),
                kind: mdmetal::ResourceKind::Texture(texture(2, 2)),
            },
        },
        mdmetal::Record::FrameBegin(1),
        mdmetal::Record::Commands {
            frame: 1,
            commands: vec![
                mdmetal::Command::BeginRenderPass(mdmetal::RenderPassDesc {
                    color_attachments: vec![Some(attachment(id(1), 2, 1))],
                    depth_attachment: Some(attachment(id(2), 1, 0)),
                    stencil_attachment: None,
                    render_target_width: 2,
                    render_target_height: 2,
                    render_target_array_length: 0,
                    default_raster_sample_count: 0,
                    visibility_result_buffer: None,
                    encoder_options: 0,
                    support_color_attachment_mapping: false,
                }),
                mdmetal::Command::DrawPrimitives(mdmetal::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 3,
                    instance_count: 1,
                    base_instance: 0,
                }),
                mdmetal::Command::EndEncoding,
            ],
        },
        mdmetal::Record::FrameEnd(1),
    ];
    metal_file::write(&path, &records).unwrap();
    let capture = metal_file::Capture::load(&path, Verification::Complete).unwrap();
    let events = lampas_query::adapter::metal::events_view(
        &capture,
        1,
        &lampas_query::EventFilter::default(),
        true,
        None,
    );
    assert_eq!(events.total, 1);
    assert_eq!(events.events.len(), 1);
    assert_eq!(events.events[0].id, 2);
    assert_eq!(events.events[0].kind, "draw");
    let frames = lampas_query::adapter::metal::frames_view(&capture);
    assert_eq!(frames.frames.len(), 1);
    assert_eq!(frames.frames[0].passes, 1);
    assert_eq!(frames.frames[0].draws, 1);
    let passes = lampas_query::adapter::metal::passes_view(&capture, 1);
    assert_eq!(passes.passes.len(), 1);
    let pass = &passes.passes[0];
    assert_eq!(pass.event, 1);
    assert_eq!(pass.end_event, Some(3));
    assert_eq!(pass.kind, "render-pass");
    assert_eq!(pass.attachments.len(), 2);
    assert_eq!(pass.attachments[0].resource, 1);
    assert_eq!(pass.attachments[0].role, "color");
    assert_eq!(pass.attachments[0].load.as_deref(), Some("clear"));
    assert_eq!(pass.attachments[0].store.as_deref(), Some("store"));
    assert_eq!(pass.attachments[1].resource, 2);
    assert_eq!(pass.attachments[1].role, "depth");
    assert_eq!(pass.attachments[1].store.as_deref(), Some("dont-care"));
}
