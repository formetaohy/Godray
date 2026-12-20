use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, run_session};
use lampas_core::ObjectId;
use lampas_metal::file as metal_file;
use lampas_metal::layout;
use lampas_model::ContentStage;
use lampas_model::metal as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-metal-{name}-{}-{sequence}",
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

fn quoted(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

struct Reply {
    text: String,
    code: i32,
}

fn run_lines(lines: &[String]) -> Vec<Reply> {
    let mut input = lines.join("\n");
    input.push('\n');
    let mut output = Vec::new();
    run_session(Cursor::new(input.into_bytes()), &mut output, false).unwrap();
    let text = String::from_utf8(output).unwrap();
    let prefix = format!("{END_SENTINEL} ");
    let mut replies = Vec::new();
    let mut current = String::new();
    for line in text.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix(&prefix) {
            let code = rest.trim().parse().unwrap();
            replies.push(Reply {
                text: std::mem::take(&mut current),
                code,
            });
        } else {
            current.push_str(line);
        }
    }
    replies
}

fn run_command(line: String) -> Reply {
    let mut replies = run_lines(&[line]);
    assert_eq!(replies.len(), 1);
    replies.remove(0)
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn capture_records() -> Vec<md::Record> {
    capture_records_with(0, 3)
}

fn capture_records_with(base: u32, draw_vertices: u32) -> Vec<md::Record> {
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
    let texture_data: Vec<u8> = (0..16).map(|value| value * 8).collect();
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
            id: id(base + 1),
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
            id: id(base + 2),
            created: 1,
            resource: md::ResourceDesc {
                name: "image".to_owned(),
                kind: md::ResourceKind::Texture(texture),
            },
        },
        md::Record::ObjectNamed {
            id: id(base + 2),
            name: "renamed".to_owned(),
        },
        md::Record::Library {
            id: id(base + 3),
            library: md::Library {
                source: true,
                data: b"source".to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(base + 4),
            function: md::Function {
                library: id(base + 3),
                name: "main".to_owned(),
            },
        },
        md::Record::RenderPipeline {
            id: id(base + 5),
            pipeline: md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
                vertex_function: id(base + 4),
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
                        texture: id(base + 2),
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
                    render_target_width: 0,
                    render_target_height: 0,
                    render_target_array_length: 0,
                    default_raster_sample_count: 0,
                    visibility_result_buffer: None,
                    encoder_options: 0,
                    support_color_attachment_mapping: false,
                }),
                md::Command::SetRenderPipelineState(Some(id(base + 5))),
                md::Command::SetFragmentBuffer {
                    index: 0,
                    resource: Some(id(base + 1)),
                    offset: 0,
                },
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: draw_vertices,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::DrawPrimitivesIndirect {
                    primitive_type: 3,
                    indirect_buffer: id(base + 1),
                    indirect_buffer_offset: 0,
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::Present {
            frame: 1,
            texture: id(base + 2),
        },
        md::Record::CallStack {
            id: 1,
            stack: lampas_core::CallStack {
                frames: vec![lampas_core::StackFrame {
                    module: "metal-app".to_owned(),
                    offset: 0x2100,
                }],
            },
        },
        md::Record::CallStack {
            id: 2,
            stack: lampas_core::CallStack {
                frames: vec![lampas_core::StackFrame {
                    module: "MetalKit".to_owned(),
                    offset: 0x4800,
                }],
            },
        },
        md::Record::ResourceStack {
            resource: id(base + 1),
            stack: 2,
        },
        md::Record::EventStacks {
            frame: 1,
            first: 1,
            stacks: vec![0, 1, 0, 0, 0, 0],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(base + 1),
            data: vec![1, 2, 3, 4, 5, 6, 7, 8],
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(base + 2),
            data: texture_data,
        },
    ]
}

fn write_capture(path: &Path) {
    metal_file::write(path, &capture_records()).unwrap();
}

fn write_capture_with(path: &Path, base: u32, draw_vertices: u32) {
    metal_file::write(path, &capture_records_with(base, draw_vertices)).unwrap();
}

#[test]
fn metal_replay_validation_reports_errors_in_cli() {
    let dir = TempDir::new("validation");
    let capture = dir.path().join("metal.lcap");
    let mut records = capture_records();
    for record in &mut records {
        if let md::Record::Commands { commands, .. } = record {
            commands.retain(|command| !matches!(command, md::Command::SetRenderPipelineState(_)));
        }
    }
    metal_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!("messages {quoted_capture} 3 --validate"));
    assert_eq!(reply.code, 1, "{}", reply.text);
    assert!(reply.text.contains("validation errors 2"), "{}", reply.text);
    assert!(
        reply.text.contains(
            "validation error frame 1 event 3: draw-primitives has no render pipeline bound"
        ),
        "{}",
        reply.text
    );
}

#[test]
fn metal_pipelines_report_linked_functions_and_legacy_compute_linkage() {
    let dir = TempDir::new("linked-pipelines");
    let capture = dir.path().join("metal.lcap");
    let mut records = capture_records();
    records.extend([
        md::Record::ComputePipeline {
            id: id(8),
            desc: md::ComputePipelineDesc { function: id(4) },
        },
        md::Record::PipelineLinking {
            pipeline: id(5),
            linking: md::PipelineLinkingDesc::LinkedRender {
                vertex: Some(Box::new(md::LinkedFunctionSet {
                    functions: vec![id(4)],
                    binary_functions: Vec::new(),
                    private_functions: Vec::new(),
                    groups: vec![md::FunctionGroup {
                        name: "hit".to_owned(),
                        functions: vec![id(4)],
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
            pipeline: id(8),
            linking: md::PipelineLinkingDesc::LinkedCompute {
                thread_group_size_is_multiple_of_thread_execution_width: true,
                max_total_threads_per_threadgroup: 256,
                required_threads_per_threadgroup: [8, 8, 1],
                support_indirect_command_buffers: false,
                support_adding_binary_functions: true,
                max_call_stack_depth: 2,
                linked: Some(Box::new(md::LinkedFunctionSet {
                    functions: vec![id(4)],
                    binary_functions: Vec::new(),
                    private_functions: Vec::new(),
                    groups: Vec::new(),
                })),
                preloaded_libraries: Vec::new(),
            },
        },
    ]);
    metal_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);

    let pipelines = run_command(format!("pipelines {quoted_capture}"));
    assert_eq!(pipelines.code, 0, "{}", pipelines.text);
    assert!(
        pipelines
            .text
            .contains("vertexLinked=functions=4:main|groups=hit=4:main"),
        "{}",
        pipelines.text
    );
    assert!(
        pipelines
            .text
            .contains("supportAddingVertexBinaryFunctions=true"),
        "{}",
        pipelines.text
    );
    assert!(
        pipelines
            .text
            .contains("8 compute function=4:main threadgroupMultiple=true maxThreads=256 requiredThreads=8x8x1 supportIndirect=false supportAddingBinaryFunctions=true maxCallStackDepth=2 linked=functions=4:main"),
        "{}",
        pipelines.text
    );

    let validation = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validation.code, 0, "{}", validation.text);
    assert!(
        validation.text.contains("pipelineLinking 2"),
        "{}",
        validation.text
    );
}

#[test]
fn metal_capture_reports_summary_resources_events_and_validation() {
    let dir = TempDir::new("summary");
    let capture = dir.path().join("metal.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);

    let summary = run_command(format!("summary {quoted_capture}"));
    assert_eq!(summary.code, 0, "{}", summary.text);
    assert!(summary.text.contains("graphics Metal"));
    assert!(summary.text.contains("device Apple GPU"));
    assert!(summary.text.contains("resources 2"));
    assert!(summary.text.contains("frame 1 commands 6"));
    assert!(summary.text.contains("frame 1 present image 2"));

    let resources = run_command(format!("resources {quoted_capture}"));
    assert_eq!(resources.code, 0, "{}", resources.text);
    assert!(resources.text.contains("resource 1 kind buffer size 8"));
    assert!(
        resources
            .text
            .contains("resource 2 kind texture2d extent 2x2")
    );
    assert!(resources.text.contains("R8G8B8A8_UNORM"));
    assert!(
        resources.text.contains("name renamed"),
        "{}",
        resources.text
    );

    let filtered = run_command(format!("resources {quoted_capture} --event 3"));
    assert_eq!(filtered.code, 0, "{}", filtered.text);
    assert!(filtered.text.contains("resource 1 kind buffer"));
    assert!(!filtered.text.contains("resource 2 kind texture2d"));

    let events = run_command(format!("events {quoted_capture}"));
    assert_eq!(events.code, 0, "{}", events.text);
    assert!(events.text.contains("event 1 begin-render-pass colors 1"));
    assert!(events.text.contains("event 2 render-pipeline #5"));
    assert!(events.text.contains("event 4 draw primitives 3"));
    assert!(
        events
            .text
            .contains("event 5 draw primitives-indirect 3 indirect #1@0")
    );
    assert!(events.text.contains("events 6"));

    let draws = run_command(format!("events {quoted_capture} --draws"));
    assert!(draws.text.contains("event 4 draw primitives 3"));
    assert!(draws.text.contains("event 5 draw primitives-indirect 3"));
    assert!(!draws.text.contains("event 1"));

    let calls = run_command(format!("events {quoted_capture} --calls"));
    assert_eq!(calls.code, 0, "{}", calls.text);
    assert!(calls.text.contains("seq queue depth call"));
    assert!(calls.text.contains("4 q0 0 draw primitives 3"));
    assert!(
        calls
            .text
            .contains("5 q0 0 draw primitives-indirect 3 indirect #1@0")
    );

    let indirect_resources = run_command(format!("resources {quoted_capture} --event 5"));
    assert_eq!(indirect_resources.code, 0, "{}", indirect_resources.text);
    assert!(indirect_resources.text.contains("resource 1 kind buffer"));
    assert!(
        !indirect_resources
            .text
            .contains("resource 2 kind texture2d")
    );

    let validate = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validate.code, 0, "{}", validate.text);
    assert!(validate.text.contains("api Metal"));
    assert!(validate.text.contains("frames 1"));

    let missing = run_command(format!("summary {quoted_capture} --frame 9"));
    assert_eq!(missing.code, 1);
    assert!(missing.text.contains("metal capture frame 9 is missing"));
}

#[test]
fn metal_content_exports_buffers_textures_and_presented_images() {
    let dir = TempDir::new("content");
    let capture = dir.path().join("metal.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let buffer_out = dir.path().join("buffer.raw");
    let content = run_command(format!(
        "content {quoted_capture} --resource 1 --stage end --out {}",
        quoted(&buffer_out)
    ));
    assert_eq!(content.code, 0, "{}", content.text);
    assert_eq!(
        std::fs::read(&buffer_out).unwrap(),
        vec![1, 2, 3, 4, 5, 6, 7, 8]
    );

    let raw_out = dir.path().join("image.raw");
    let content = run_command(format!(
        "content {quoted_capture} --resource 2 --out {}",
        quoted(&raw_out)
    ));
    assert_eq!(content.code, 0, "{}", content.text);
    assert_eq!(std::fs::read(&raw_out).unwrap().len(), 16);

    let png_out = dir.path().join("image.png");
    let content = run_command(format!(
        "content {quoted_capture} --resource 2 --out {}",
        quoted(&png_out)
    ));
    assert_eq!(content.code, 0, "{}", content.text);
    assert!(png_out.is_file());

    let screenshot = dir.path().join("shot.png");
    let shot = run_command(format!(
        "content {quoted_capture} --out {}",
        quoted(&screenshot)
    ));
    assert_eq!(shot.code, 0, "{}", shot.text);
    assert!(shot.text.contains("png"));
    assert!(screenshot.is_file());

    let directory = dir.path().join("all");
    let all = run_command(format!(
        "content {quoted_capture} --resource 2 --dir {}",
        quoted(&directory)
    ));
    assert_eq!(all.code, 0, "{}", all.text);
    assert!(all.text.contains("files=1"));

    let missing = run_command(format!(
        "content {quoted_capture} --resource 1 --out {}",
        quoted(&buffer_out)
    ));
    assert_eq!(missing.code, 1);
    assert!(
        missing.text.contains("destination exists")
            || missing.text.contains("already exists")
            || missing.text.contains("exists")
    );

    let bad_mip = run_command(format!(
        "content {quoted_capture} --resource 2 --mip 1 --out {}",
        quoted(&dir.path().join("bad.raw"))
    ));
    assert_eq!(bad_mip.code, 1);
    assert!(bad_mip.text.contains("has no mip 1 layer 0"));

    let stats = run_command(format!("stats {quoted_capture} --resource 1"));
    assert_eq!(stats.code, 0, "{}", stats.text);
    assert_eq!(
        stats.text,
        "resource 1 buffer buffer stage=end bytes=8B\nmin=1 max=8 mean=4.5 nonzero=8 distinct=8\n"
    );
    let stats = run_command(format!("stats {quoted_capture} --resource 2"));
    assert_eq!(stats.code, 0, "{}", stats.text);
    for expected in [
        "resource 2 texture2d renamed stage=end format=VK_FORMAT_R8G8B8A8_UNORM aspect=color extent=2x2x1 mip=0 layer=0 sample=0",
        "pixels=4 nonzeroPixels=4 bounds=0,0,0..1,1,0",
        "channel r min=0 max=0.376471 mean=0.188235 nonzero=3 nan=0 posInf=0 negInf=0",
        "channel g min=0.031373 max=0.407843 mean=0.219608 nonzero=4 nan=0 posInf=0 negInf=0",
        "channel a min=0.094118 max=0.470588 mean=0.282353 nonzero=4 nan=0 posInf=0 negInf=0",
    ] {
        assert!(
            stats.text.contains(expected),
            "missing {expected:?} in {}",
            stats.text
        );
    }
    let buffer_reject = run_command(format!("stats {quoted_capture} --resource 1 --mip 1"));
    assert_eq!(buffer_reject.code, 1);
    assert!(
        buffer_reject
            .text
            .contains("is a buffer and has no subresources")
    );

    let dds_out = dir.path().join("image.dds");
    let content = run_command(format!(
        "content {quoted_capture} --resource 2 --out {}",
        quoted(&dds_out)
    ));
    assert_eq!(content.code, 0, "{}", content.text);
    assert!(content.text.contains("dds"), "{}", content.text);
    let bytes = std::fs::read(&dds_out).unwrap();
    assert_eq!(bytes.len(), 148 + 16);
    assert_eq!(&bytes[..4], b"DDS ");
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 2);
    assert_eq!(u32::from_le_bytes(bytes[16..20].try_into().unwrap()), 2);
    assert_eq!(u32::from_le_bytes(bytes[128..132].try_into().unwrap()), 28);
    assert_eq!(
        bytes[148..],
        (0..16_u8).map(|value| value * 8).collect::<Vec<_>>()[..]
    );
    let buffer_dds = dir.path().join("buffer.dds");
    let content = run_command(format!(
        "content {quoted_capture} --resource 1 --out {}",
        quoted(&buffer_dds)
    ));
    assert_eq!(content.code, 1);
    assert!(
        content.text.contains("unsupported .dds"),
        "{}",
        content.text
    );
}

fn write_msaa_indirect_capture(path: &Path) {
    let texture = md::TextureDesc {
        texture_type: layout::TEXTURE_TYPE_2D_MULTISAMPLE,
        pixel_format: 70,
        width: 2,
        height: 2,
        depth: 1,
        mipmap_level_count: 1,
        sample_count: 4,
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
        max_command_count: 2,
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
    let content: Vec<u8> = (0..64).map(|value| value as u8).collect();
    let records = vec![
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
                name: "msaa".to_owned(),
                kind: md::ResourceKind::Texture(texture),
            },
        },
        md::Record::Resource {
            id: id(3),
            created: 1,
            resource: md::ResourceDesc {
                name: "icb".to_owned(),
                kind: md::ResourceKind::IndirectCommandBuffer(icb),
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
                data: b"source".to_vec(),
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
                name: "main".to_owned(),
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
                sample_count: 4,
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
                        texture: id(2),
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
                md::Command::SetRenderPipelineState(Some(id(7))),
                md::Command::SetFragmentBuffer {
                    index: 0,
                    resource: Some(id(1)),
                    offset: 0,
                },
                md::Command::ExecuteIndirect {
                    buffer: id(3),
                    range: md::IndirectRange::Range {
                        location: 0,
                        length: 1,
                    },
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::IndirectCommands {
            frame: 1,
            buffer: id(3),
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
            texture: id(2),
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(2),
            data: content,
        },
    ];
    metal_file::write(path, &records).unwrap();
}

#[test]
fn metal_capture_reports_multisample_textures_and_indirect_commands() {
    let dir = TempDir::new("msaa-indirect");
    let capture = dir.path().join("metal.lcap");
    write_msaa_indirect_capture(&capture);
    let quoted_capture = quoted(&capture);

    let resources = run_command(format!("resources {quoted_capture}"));
    assert_eq!(resources.code, 0, "{}", resources.text);
    assert!(
        resources
            .text
            .contains("resource 2 kind texture2d-multisample extent 2x2 array 1 mips 1 samples 4")
    );
    assert!(
        resources
            .text
            .contains("resource 3 kind indirect-command-buffer commands 2 types 0x1")
    );

    let events = run_command(format!("events {quoted_capture}"));
    assert_eq!(events.code, 0, "{}", events.text);
    assert!(
        events
            .text
            .contains("event 4 execute-indirect #3 commands 0..1")
    );
    let draws = run_command(format!("events {quoted_capture} --draws"));
    assert!(
        draws
            .text
            .contains("event 4 execute-indirect #3 commands 0..1")
    );
    assert!(!draws.text.contains("event 1"));

    let used_by = run_command(format!("resources {quoted_capture} --event 4"));
    assert_eq!(used_by.code, 0, "{}", used_by.text);
    assert!(used_by.text.contains("resource 1 kind buffer"));
    assert!(
        used_by
            .text
            .contains("resource 3 kind indirect-command-buffer")
    );
    assert!(
        !used_by
            .text
            .contains("resource 2 kind texture2d-multisample")
    );

    let validate = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validate.code, 0, "{}", validate.text);
    assert!(validate.text.contains("api Metal"));

    let sample_out = dir.path().join("sample1.raw");
    let content = run_command(format!(
        "content {quoted_capture} --resource 2 --sample 1 --out {}",
        quoted(&sample_out)
    ));
    assert_eq!(content.code, 0, "{}", content.text);
    assert_eq!(
        std::fs::read(&sample_out).unwrap(),
        (16..32).collect::<Vec<u8>>()
    );

    let directory = dir.path().join("all");
    let all = run_command(format!(
        "content {quoted_capture} --resource 2 --dir {}",
        quoted(&directory)
    ));
    assert_eq!(all.code, 0, "{}", all.text);
    assert!(all.text.contains("files=4"));
    for sample in 0..4u8 {
        let path = directory.join(format!("2-sample{sample}-mip0-layer0.raw"));
        let expected: Vec<u8> = (sample * 16..(sample + 1) * 16).collect();
        assert_eq!(std::fs::read(path).unwrap(), expected);
    }

    let bad = run_command(format!(
        "content {quoted_capture} --resource 2 --sample 4 --out {}",
        quoted(&dir.path().join("bad.raw"))
    ));
    assert_eq!(bad.code, 1);
    assert!(bad.text.contains("has no sample 4"));
}

fn write_trace_capture(path: &Path) {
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
    let source = r#"
#include <metal_stdlib>
using namespace metal;
vertex float4 vs() {
}
fragment float4 fs(float4 p [[position]]) {
    float x = p.x;
    return float4(x);
}
"#;
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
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
                    length: 4,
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
                data: source.as_bytes().to_vec(),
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
                name: "fs".to_owned(),
            },
        },
        md::Record::Function {
            id: id(5),
            function: md::Function {
                library: id(3),
                name: "vs".to_owned(),
            },
        },
        md::Record::RenderPipeline {
            id: id(6),
            pipeline: md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
                vertex_function: id(5),
                fragment_function: Some(id(4)),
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
                        texture: id(2),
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
                    render_target_width: 0,
                    render_target_height: 0,
                    render_target_array_length: 0,
                    default_raster_sample_count: 0,
                    visibility_result_buffer: None,
                    encoder_options: 0,
                    support_color_attachment_mapping: false,
                }),
                md::Command::SetRenderPipelineState(Some(id(6))),
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 1,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            data: vec![0; 4],
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(2),
            data: vec![0; 16],
        },
    ];
    metal_file::write(path, &records).unwrap();
}

#[test]
fn metal_shader_trace_validates_selection_and_reports_instrumentation_errors() {
    let dir = TempDir::new("trace");
    let capture = dir.path().join("metal.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let stage = run_command(format!(
        "trace {quoted_capture} 4 --stage fragment --pixel 0 0 --stage geometry"
    ));
    assert_ne!(stage.code, 0);
    let unsupported = run_command(format!("trace {quoted_capture} 4 --stage geometry"));
    assert_eq!(unsupported.code, 1);
    assert!(
        unsupported
            .text
            .contains("supports only vertex, fragment, compute, object, mesh and tile stages"),
        "{}",
        unsupported.text
    );
    let export = run_command(format!(
        "trace {quoted_capture} 4 --stage fragment --pixel 0 0 --export main"
    ));
    assert_eq!(export.code, 1);
    assert!(
        export.text.contains(
            "--export is only supported for Direct3D 12 ray tracing and state object shader traces"
        ),
        "{}",
        export.text
    );
    let records = run_command(format!(
        "trace {quoted_capture} 4 --stage fragment --pixel 0 0 --records 0"
    ));
    assert_eq!(records.code, 1);
    let missing_event = run_command(format!(
        "trace {quoted_capture} 0 --stage fragment --pixel 0 0"
    ));
    assert_eq!(missing_event.code, 1);
    assert!(
        missing_event.text.contains("has no event 0"),
        "{}",
        missing_event.text
    );
    let missing_pixel = run_command(format!("trace {quoted_capture} 4 --stage fragment"));
    assert_eq!(missing_pixel.code, 1);
    assert!(
        missing_pixel.text.contains("requires --pixel X Y"),
        "{}",
        missing_pixel.text
    );
    let no_fragment = run_command(format!(
        "trace {quoted_capture} 4 --stage fragment --pixel 0 0"
    ));
    assert_eq!(no_fragment.code, 1);
    assert!(
        no_fragment.text.contains("has no fragment function"),
        "{}",
        no_fragment.text
    );

    let valid = dir.path().join("valid.lcap");
    write_trace_capture(&valid);
    let quoted_valid = quoted(&valid);
    let bad_source = run_command(format!(
        "trace {quoted_valid} 3 --stage vertex --vertex 0 --instance 0"
    ));
    assert_eq!(bad_source.code, 1, "{}", bad_source.text);
    assert!(
        bad_source
            .text
            .contains("Metal shader trace instrumentation"),
        "{}",
        bad_source.text
    );
    assert!(
        bad_source.text.contains("no traceable scalar values"),
        "{}",
        bad_source.text
    );
    let missing = run_command(format!(
        "trace {quoted_valid} 9 --stage fragment --pixel 0 0"
    ));
    assert_eq!(missing.code, 1);
    assert!(missing.text.contains("has no event 9"), "{}", missing.text);
    if !cfg!(target_os = "macos") {
        let trace = run_command(format!(
            "trace {quoted_valid} 3 --stage fragment --pixel 0 0"
        ));
        assert_eq!(trace.code, 1, "{}", trace.text);
        assert!(
            trace.text.contains("only available on macOS"),
            "{}",
            trace.text
        );
    }
}

#[test]
fn metal_shader_instrumentation_validates_selection_and_plans() {
    let dir = TempDir::new("instrumentation");
    let capture = dir.path().join("metal.lcap");
    write_trace_capture(&capture);
    let quoted_capture = quoted(&capture);
    let missing_stage = run_command(format!("instrumentation --event 3 {quoted_capture}"));
    assert_eq!(missing_stage.code, 1, "{}", missing_stage.text);
    assert!(
        missing_stage
            .text
            .contains("--event and --stage must be provided together"),
        "{}",
        missing_stage.text
    );
    let frame = run_command(format!("instrumentation {quoted_capture}"));
    assert_eq!(frame.code, 1, "{}", frame.text);
    assert!(
        frame
            .text
            .contains("Metal shader instrumentation requires --event and --stage"),
        "{}",
        frame.text
    );
    let stage = run_command(format!(
        "instrumentation --event 3 --stage geometry {quoted_capture}"
    ));
    assert_eq!(stage.code, 1, "{}", stage.text);
    assert!(
        stage
            .text
            .contains("supports only vertex, fragment, compute, object, mesh and tile stages"),
        "{}",
        stage.text
    );
    let missing = run_command(format!(
        "instrumentation --event 9 --stage fragment {quoted_capture}"
    ));
    assert_eq!(missing.code, 1, "{}", missing.text);
    assert!(missing.text.contains("has no event 9"), "{}", missing.text);
    let records = run_command(format!(
        "instrumentation --event 3 --stage fragment --pixel 0 0 --records 0 {quoted_capture}"
    ));
    assert_eq!(records.code, 1, "{}", records.text);
    assert!(records.text.contains("between 1 and"), "{}", records.text);
    if !cfg!(target_os = "macos") {
        let valid = run_command(format!(
            "instrumentation --event 3 --stage fragment {quoted_capture}"
        ));
        assert_eq!(valid.code, 1, "{}", valid.text);
        assert!(
            valid.text.contains("only available on macOS"),
            "{}",
            valid.text
        );
        let values = run_command(format!(
            "instrumentation --event 3 --stage fragment --pixel 0 0 {quoted_capture}"
        ));
        assert_eq!(values.code, 1, "{}", values.text);
        assert!(
            values.text.contains("only available on macOS"),
            "{}",
            values.text
        );
    }
}

#[test]
fn metal_shader_messages_plan_and_report_empty_source_messages() {
    let dir = TempDir::new("messages");
    let capture = dir.path().join("metal.lcap");
    write_trace_capture(&capture);
    let quoted_capture = quoted(&capture);
    let messages = run_command(format!("messages {quoted_capture} 3"));
    assert_eq!(messages.code, 0, "{}", messages.text);
    assert!(
        messages
            .text
            .contains("messages event=3 pipeline=6 sites=0 count=0 capacity=1024 truncated 0"),
        "{}",
        messages.text
    );
    let limited = run_command(format!(
        "messages {quoted_capture} 3 --stage fragment --limit 2"
    ));
    assert_eq!(limited.code, 0, "{}", limited.text);
    assert!(
        limited
            .text
            .contains("messages event=3 pipeline=6 sites=0 count=0 capacity=2 truncated 0"),
        "{}",
        limited.text
    );
    let not_draw = run_command(format!("messages {quoted_capture} 4"));
    assert_eq!(not_draw.code, 1, "{}", not_draw.text);
    assert!(
        not_draw
            .text
            .contains("Metal shader messages require a draw, dispatch or tile event"),
        "{}",
        not_draw.text
    );
}

#[test]
fn metal_replay_and_unsupported_commands_report_clearly() {
    let dir = TempDir::new("replay");
    let capture = dir.path().join("metal.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let replay = run_command(format!("replay {quoted_capture}"));
    assert_eq!(replay.code, 1);
    if cfg!(target_os = "macos") {
        assert!(
            !replay.text.contains("only available on macOS"),
            "{}",
            replay.text
        );
    } else {
        assert!(replay.text.contains("only available on macOS"));
    }
    let draw = run_command(format!("draw {quoted_capture} 4"));
    assert_eq!(draw.code, 0, "{}", draw.text);
    assert!(draw.text.contains("pipeline 5"), "{}", draw.text);
    let event = run_command(format!("replay {quoted_capture} --event 4"));
    assert_eq!(event.code, 1);
    assert!(
        !event.text.contains("does not support --event"),
        "{}",
        event.text
    );
    if !cfg!(target_os = "macos") {
        assert!(
            event.text.contains("only available on macOS"),
            "{}",
            event.text
        );
    }
    let missing_event = run_command(format!("replay {quoted_capture} --event 0"));
    assert_eq!(missing_event.code, 1);
    assert!(
        missing_event.text.contains("has no event 0"),
        "{}",
        missing_event.text
    );
    let messages = run_command(format!("messages {quoted_capture} 1"));
    assert_eq!(messages.code, 1, "{}", messages.text);
    assert!(
        messages
            .text
            .contains("Metal shader messages require a draw, dispatch or tile event"),
        "{}",
        messages.text
    );
    let messages_limit = run_command(format!("messages {quoted_capture} 4 --limit 0"));
    assert_eq!(messages_limit.code, 1, "{}", messages_limit.text);
    assert!(
        messages_limit.text.contains("shader message limit"),
        "{}",
        messages_limit.text
    );
    let messages_stage = run_command(format!(
        "messages {quoted_capture} 4 --stage tessellation-control"
    ));
    assert_eq!(messages_stage.code, 1, "{}", messages_stage.text);
    assert!(
        messages_stage
            .text
            .contains("Metal shader messages supports only"),
        "{}",
        messages_stage.text
    );
    let missing_image = run_command(format!("replay {quoted_capture} --image 99"));
    assert_eq!(missing_image.code, 1);
    assert!(
        missing_image.text.contains("has no resource 99"),
        "{}",
        missing_image.text
    );
    let bad_profile = run_command(format!("profile {quoted_capture} --frame 9"));
    assert_eq!(bad_profile.code, 1);
    assert!(
        bad_profile.text.contains("frame 9 is missing"),
        "{}",
        bad_profile.text
    );
    if !cfg!(target_os = "macos") {
        let profile = run_command(format!("profile {quoted_capture} --frame 1"));
        assert_eq!(profile.code, 1);
        assert!(
            profile.text.contains("only available on macOS"),
            "{}",
            profile.text
        );
    }
    let bad = dir.path().join("bad.raw");
    std::fs::write(&bad, vec![0u8; 7]).unwrap();
    let override_content = run_command(format!(
        "replay {quoted_capture} --content 1={}",
        quoted(&bad)
    ));
    assert_eq!(override_content.code, 1);
    assert!(
        override_content.text.contains("expected 8"),
        "{}",
        override_content.text
    );
    let shader = dir.path().join("shader.metal");
    std::fs::write(&shader, [0xffu8, 0xfe]).unwrap();
    let override_shader = run_command(format!(
        "replay {quoted_capture} --shader 3={}",
        quoted(&shader)
    ));
    assert_eq!(override_shader.code, 1, "{}", override_shader.text);
    assert!(
        override_shader.text.contains("valid UTF-8"),
        "{}",
        override_shader.text
    );
    let override_missing = run_command(format!(
        "replay {quoted_capture} --shader 1={}",
        quoted(&shader)
    ));
    assert_eq!(override_missing.code, 1, "{}", override_missing.text);
    assert!(
        override_missing.text.contains("Metal library 1 is missing"),
        "{}",
        override_missing.text
    );
    let edit = dir.path().join("edit.raw");
    std::fs::write(&edit, vec![2u8; 8]).unwrap();
    let boundary_edit = run_command(format!(
        "replay {quoted_capture} --event 4 --edit 1:1={}",
        quoted(&edit)
    ));
    assert_eq!(boundary_edit.code, 1, "{}", boundary_edit.text);
    assert!(
        boundary_edit
            .text
            .contains("content edits by event cannot be combined with a replay boundary"),
        "{}",
        boundary_edit.text
    );
    let override_edit = run_command(format!(
        "replay {quoted_capture} --edit 9:1={}",
        quoted(&edit)
    ));
    assert_eq!(override_edit.code, 1, "{}", override_edit.text);
    assert!(
        override_edit
            .text
            .contains("event 9 does not exist in frame 1"),
        "{}",
        override_edit.text
    );
    let listed = run_command(format!("shaders {quoted_capture}"));
    assert_eq!(listed.code, 0, "{}", listed.text);
    assert!(
        listed.text.contains("library:3 source 6 4:main"),
        "{}",
        listed.text
    );
    let dump = dir.path().join("dump");
    let dumped = run_command(format!("shaders {quoted_capture} --dump {}", quoted(&dump)));
    assert_eq!(dumped.code, 0, "{}", dumped.text);
    assert_eq!(
        std::fs::read(dump.join("library-3.metal")).unwrap(),
        b"source"
    );
}

fn write_minimal_capture(path: &Path, fill: u8) {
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
                name: "buffer".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 4,
                    options: 0,
                }),
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: Vec::new(),
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            data: vec![fill; 4],
        },
    ];
    metal_file::write(path, &records).unwrap();
}

#[test]
fn metal_reports_neutral_draw_usage_history_geometry_pipelines_and_submissions() {
    let dir = TempDir::new("query");
    let capture = dir.path().join("metal.lcap");
    let mut vertices = Vec::new();
    for vertex in [[0.0f32, 0.0], [0.5, 1.0], [1.0, 0.0]] {
        for component in vertex {
            vertices.extend_from_slice(&component.to_le_bytes());
        }
    }
    let indices: Vec<u8> = [0u16, 1, 2]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let start_image: Vec<u8> = [10u8, 20, 30, 255]
        .iter()
        .cycle()
        .take(16)
        .copied()
        .collect();
    let end_image: Vec<u8> = [40u8, 80, 120, 255]
        .iter()
        .cycle()
        .take(16)
        .copied()
        .collect();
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
            registry_id: 3,
        }),
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "vertices".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 24,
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
                    length: 6,
                    options: 0,
                }),
            },
        },
        md::Record::Resource {
            id: id(3),
            created: 1,
            resource: md::ResourceDesc {
                name: "target".to_owned(),
                kind: md::ResourceKind::Texture(texture),
            },
        },
        md::Record::Library {
            id: id(4),
            library: md::Library {
                source: true,
                data: b"#include <metal_stdlib>\nusing namespace metal;\nstruct VIn { float2 pos [[attribute(0)]]; };\nstruct VOut { float4 position [[position]]; float2 uv; };\nvertex VOut main(VIn in [[stage_in]], uint vid [[vertex_id]]) {\n    VOut out;\n    out.position = float4(in.pos, 0.0, 1.0);\n    out.uv = in.pos;\n    return out;\n}\n".to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(5),
            function: md::Function {
                library: id(4),
                name: "main".to_owned(),
            },
        },
        md::Record::RenderPipeline {
            id: id(6),
            pipeline: md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
                vertex_function: id(5),
                fragment_function: None,
                vertex_descriptor: Some(md::VertexDescriptorDesc {
                    attributes: vec![Some(md::VertexAttributeDesc {
                        format: 28,
                        offset: 0,
                        buffer_index: 0,
                    })],
                    layouts: vec![md::VertexBufferLayoutDesc {
                        stride: 8,
                        step_function: 1,
                        step_rate: 1,
                    }],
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
                md::Command::SetRenderPipelineState(Some(id(6))),
                md::Command::SetVertexBuffer {
                    index: 0,
                    resource: Some(id(1)),
                    offset: 0,
                },
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 3,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::DrawIndexedPrimitives(md::DrawIndexedArguments {
                    primitive_type: 3,
                    index_count: 3,
                    index_type: 0,
                    index_buffer: Some(id(2)),
                    index_buffer_offset: 0,
                    instance_count: 1,
                    base_vertex: 0,
                    base_instance: 0,
                }),
                md::Command::EndEncoding,
            ],
        },
        md::Record::Present {
            frame: 1,
            texture: id(3),
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: vertices,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(2),
            data: indices,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(3),
            data: start_image,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(3),
            data: end_image,
        },
    ];
    metal_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);

    let draw = run_command(format!("draw {quoted_capture} 4"));
    assert_eq!(draw.code, 0, "{}", draw.text);
    for expected in [
        "frame 1 event 4",
        "command draw primitives 3 vertex 0..3 instances 1 base 0",
        "pipeline 6",
        "pipeline-render vertex=#5 fragment=none samples=1 topology=0 colors=1 blendTargets=0 attributes=1 layouts=1 alphaToCoverage=false raster=true",
        "render-targets color[0] depth none",
        "topology 3 vertex-buffers 1 index-buffer none viewports 0 scissors 0 stencil-ref 0",
        "vertex-buffer 0 resource 1 offset 0 stride 8",
        "depth-stencil-state none",
    ] {
        assert!(
            draw.text.contains(expected),
            "missing {expected:?} in {}",
            draw.text
        );
    }

    let usage = run_command(format!("usage {quoted_capture} 3"));
    assert_eq!(usage.code, 0, "{}", usage.text);
    assert!(
        usage.text.contains("resource 3 texture2d target"),
        "{}",
        usage.text
    );
    assert!(
        usage
            .text
            .contains("1 write begin-render-pass colors 1 depth none stencil none"),
        "{}",
        usage.text
    );
    let used = run_command(format!("resources {quoted_capture} --event 1"));
    assert!(
        used.text.contains("resource 3 kind texture2d"),
        "{}",
        used.text
    );
    assert!(
        !used.text.contains("resource 1 kind buffer"),
        "{}",
        used.text
    );

    let history = run_command(format!("history {quoted_capture} 1 0"));
    assert_eq!(history.code, 0, "{}", history.text);
    for expected in [
        "image 3 VK_FORMAT_R8G8B8A8_UNORM 2x2 pixel 1,0",
        "mip=0 layer=0 aspect=color samples=1 writers=1",
        "event 1 render-pass \"begin-render-pass colors 1 depth none stencil none\"",
        "firstChange -",
    ] {
        assert!(
            history.text.contains(expected),
            "missing {expected:?} in {}",
            history.text
        );
    }

    let geometry = run_command(format!("geometry {quoted_capture} 4"));
    assert_eq!(geometry.code, 0, "{}", geometry.text);
    for expected in [
        "event 4 draw \"draw primitives 3 vertex 0..3 instances 1 base 0\"",
        "sub=0 of 1 vertices elements=3 instances=1 firstInstance=0 firstElement=0 vertexOffset=0 instance=0 shown=3 skipped=0",
        "column location=0 binding=0 format=R32G32_SFLOAT components=2",
        "index vertex a0",
        "- 0 0,0",
        "- 1 0.5,1",
        "- 2 1,0",
        "stage vertex inputs=2 outputs=2",
        "stageColumn vertex input name=pos location=0 format=float2 components=2",
        "stageColumn vertex input name=vid format=uint builtin=VertexId components=1",
        "stageColumn vertex output name=position format=float4 builtin=Position components=4",
        "stageColumn vertex output name=uv format=float2 components=2",
    ] {
        assert!(
            geometry.text.contains(expected),
            "missing {expected:?} in {}",
            geometry.text
        );
    }
    let json = run_command(format!("geometry {quoted_capture} 4 --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["event"], 4);
    assert_eq!(parsed["draw"]["indexed"], false);
    assert_eq!(parsed["draw"]["elements"], 3);
    assert_eq!(
        parsed["draw"]["columns"][0]["format"],
        "VK_FORMAT_R32G32_SFLOAT"
    );
    assert!(parsed["draw"]["rows"][0]["index"].is_null());
    assert_eq!(parsed["draw"]["rows"][1]["vertex"], 1);
    assert_eq!(parsed["draw"]["rows"][1]["values"][0][0], 0.5);
    assert_eq!(parsed["draw"]["rows"][1]["values"][0][1], 1.0);
    assert_eq!(parsed["stages"][0]["stage"], "vertex");
    assert_eq!(parsed["stages"][0]["entry"], "main");
    assert_eq!(parsed["stages"][0]["inputs"][0]["name"], "pos");
    assert_eq!(parsed["stages"][0]["inputs"][1]["builtin"], "VertexId");
    assert_eq!(parsed["stages"][0]["outputs"][0]["builtin"], "Position");
    assert_eq!(parsed["stages"][0]["outputs"][1]["format"], "float2");
    let indexed = run_command(format!("geometry {quoted_capture} 5"));
    assert_eq!(indexed.code, 0, "{}", indexed.text);
    for expected in ["indexed", "0 0 0,0", "1 1 0.5,1", "2 2 1,0"] {
        assert!(
            indexed.text.contains(expected),
            "missing {expected:?} in {}",
            indexed.text
        );
    }

    let pipelines = run_command(format!("pipelines {quoted_capture}"));
    assert!(
        pipelines
            .text
            .contains("6 render vertex=5:main fragment=none samples=1 topology=0 colors=1 blendTargets=0 attributes=1 layouts=1 alphaToCoverage=false raster=true"),
        "{}",
        pipelines.text
    );
    let submissions = run_command(format!("submissions {quoted_capture}"));
    assert!(
        submissions.text.contains("1 execute 0 commands 6"),
        "{}",
        submissions.text
    );
    assert!(
        submissions.text.contains("2 present - texture 3"),
        "{}",
        submissions.text
    );
    let timing = run_command(format!("timing {quoted_capture}"));
    assert!(timing.text.contains("timing 0"), "{}", timing.text);

    let draw_json = run_command(format!("draw {quoted_capture} 4 --json"));
    assert_eq!(draw_json.code, 0, "{}", draw_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&draw_json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["event"], 4);
    assert_eq!(parsed["pipeline"], 6);
    assert_eq!(parsed["pipeline_kind"], "pipeline-render");
    assert_eq!(parsed["render_targets"][0]["resource"], 3);
    assert_eq!(parsed["vertex_buffers"][0]["resource"], 1);
    assert!(parsed["resources"].is_array());

    let history_json = run_command(format!("history {quoted_capture} 1 0 --json"));
    assert_eq!(history_json.code, 0, "{}", history_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&history_json.text).unwrap();
    assert_eq!(parsed["image"], 3);
    assert_eq!(parsed["format"], "VK_FORMAT_R8G8B8A8_UNORM");
    assert_eq!(parsed["aspect"], "color");
    assert_eq!(parsed["writers"][0]["event"], 1);
    assert_eq!(parsed["writers"][0]["kind"], "render-pass");

    let timing_json = run_command(format!("timing {quoted_capture} --json"));
    assert_eq!(timing_json.code, 0, "{}", timing_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&timing_json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["timestamp_frequency"], 0);
}

#[test]
fn metal_timing_decodes_gpu_spans_and_visibility_queries() {
    let dir = TempDir::new("timing");
    let capture = dir.path().join("metal.lcap");
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: id(10),
            created: 1,
            resource: md::ResourceDesc {
                name: "visibility".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 16,
                    options: 0,
                }),
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginRenderPass(md::RenderPassDesc {
                    color_attachments: Vec::new(),
                    depth_attachment: None,
                    stencil_attachment: None,
                    visibility_result_buffer: Some(id(10)),
                    encoder_options: 0,
                    support_color_attachment_mapping: false,
                    render_target_width: 0,
                    render_target_height: 0,
                    render_target_array_length: 0,
                    default_raster_sample_count: 0,
                }),
                md::Command::SetVisibilityResultMode { mode: 2, offset: 8 },
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 3,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::EndEncoding,
            ],
        },
        md::Record::GpuTiming {
            frame: 1,
            timing: md::GpuTiming {
                first_event: 1,
                last_event: 4,
                start_nanoseconds: 1_000_000,
                end_nanoseconds: 3_500_000,
            },
        },
        md::Record::GpuTiming {
            frame: 1,
            timing: md::GpuTiming {
                first_event: 1,
                last_event: 2,
                start_nanoseconds: 500_000,
                end_nanoseconds: 750_000,
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(10),
            data: [0u8; 8].into_iter().chain(42u64.to_le_bytes()).collect(),
        },
    ];
    metal_file::write(&capture, &records).unwrap();
    let timing = run_command(format!("timing {}", quoted(&capture)));
    assert_eq!(timing.code, 0, "{}", timing.text);
    for expected in [
        "timestamp-frequency 0",
        "event pool begin..end start ns share label",
        "1 0 1..4 500000 2500000",
        "1 0 1..2 0 250000",
        "2 10 1 0 visibility-counting value=42",
    ] {
        assert!(
            timing.text.contains(expected),
            "missing {expected:?} in {}",
            timing.text
        );
    }
}

#[test]
fn metal_diff_compares_captures_and_content() {
    let dir = TempDir::new("diff");
    let left = dir.path().join("left.lcap");
    let right = dir.path().join("right.lcap");
    write_minimal_capture(&left, 3);
    write_minimal_capture(&right, 3);
    let same = run_command(format!("diff {} {}", quoted(&left), quoted(&right)));
    assert_eq!(same.code, 0, "{}", same.text);
    assert!(same.text.contains("identical 1"), "{}", same.text);
    assert!(same.text.contains("resources 1 1 1"), "{}", same.text);
    std::fs::remove_file(&right).unwrap();
    write_minimal_capture(&right, 4);
    let different = run_command(format!(
        "diff {} {} --content",
        quoted(&left),
        quoted(&right)
    ));
    assert_eq!(different.code, 0, "{}", different.text);
    assert!(different.text.contains("identical 0"), "{}", different.text);
    assert!(
        different.text.contains("contentDivergences 1"),
        "{}",
        different.text
    );
    assert!(
        different.text.contains("firstByte=0 left=0x03 right=0x04"),
        "{}",
        different.text
    );
}

#[test]
fn metal_diff_reports_multisample_and_combined_depth_stencil_images() {
    let dir = TempDir::new("diff-aspects");
    let write = |path: &Path, texture: md::TextureDesc, data: Vec<u8>| {
        let records = vec![
            md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
            md::Record::Device(md::DeviceInfo {
                name: "Apple GPU".to_owned(),
                registry_id: 3,
            }),
            md::Record::Resource {
                id: id(1),
                created: 1,
                resource: md::ResourceDesc {
                    name: "image".to_owned(),
                    kind: md::ResourceKind::Texture(texture),
                },
            },
            md::Record::FrameBegin(1),
            md::Record::Commands {
                frame: 1,
                commands: Vec::new(),
            },
            md::Record::FrameEnd(1),
            md::Record::Content {
                frame: 1,
                stage: ContentStage::End,
                resource: id(1),
                data,
            },
        ];
        metal_file::write(path, &records).unwrap();
    };
    let mut msaa = md::TextureDesc {
        texture_type: layout::TEXTURE_TYPE_2D_MULTISAMPLE,
        pixel_format: 70,
        width: 2,
        height: 2,
        depth: 1,
        mipmap_level_count: 1,
        sample_count: 4,
        array_length: 1,
        usage: 5,
        options: 0,
    };
    let left = dir.path().join("msaa-left.lcap");
    let right = dir.path().join("msaa-right.lcap");
    let mut data = Vec::new();
    for sample in 0..4u8 {
        for pixel in 0..4u8 {
            data.extend_from_slice(&[sample * 20 + pixel, 10, 20, 255]);
        }
    }
    let mut changed = data.clone();
    changed[16] = changed[16].saturating_add(5);
    write(&left, msaa, data);
    write(&right, msaa, changed);
    let json = run_command(format!(
        "diff {} {} --content --json",
        quoted(&left),
        quoted(&right)
    ));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["content_count"], 1, "{}", json.text);
    assert_eq!(
        parsed["content_divergences"][0]["slot"],
        "color mip=0 layer=0 sample=1"
    );
    assert_eq!(
        parsed["content_divergences"][0]["image"]["differing_pixels"],
        1
    );

    msaa.texture_type = layout::TEXTURE_TYPE_2D;
    msaa.sample_count = 1;
    msaa.pixel_format = 255;
    msaa.mipmap_level_count = 1;
    let base_data = vec![1, 0, 0, 5, 2, 0, 0, 6, 3, 0, 0, 7, 4, 0, 0, 8];
    let base = dir.path().join("ds-base.lcap");
    let stencil = dir.path().join("ds-stencil.lcap");
    let depth = dir.path().join("ds-depth.lcap");
    let mut stencil_data = base_data.clone();
    stencil_data[3] = 9;
    let mut depth_data = base_data.clone();
    depth_data[0] = 4;
    write(&base, msaa, base_data);
    write(&stencil, msaa, stencil_data);
    write(&depth, msaa, depth_data);
    let stencil_diff = run_command(format!(
        "diff {} {} --content --json",
        quoted(&base),
        quoted(&stencil)
    ));
    assert_eq!(stencil_diff.code, 0, "{}", stencil_diff.text);
    let parsed: serde_json::Value = serde_json::from_str(&stencil_diff.text).unwrap();
    assert_eq!(parsed["content_count"], 1, "{}", stencil_diff.text);
    assert_eq!(
        parsed["content_divergences"][0]["slot"],
        "stencil mip=0 layer=0 sample=0"
    );
    assert_eq!(
        parsed["content_divergences"][0]["image"]["aspect"],
        "stencil"
    );
    let depth_diff = run_command(format!(
        "diff {} {} --content --json",
        quoted(&base),
        quoted(&depth)
    ));
    assert_eq!(depth_diff.code, 0, "{}", depth_diff.text);
    let parsed: serde_json::Value = serde_json::from_str(&depth_diff.text).unwrap();
    assert_eq!(parsed["content_count"], 1, "{}", depth_diff.text);
    assert_eq!(
        parsed["content_divergences"][0]["slot"],
        "depth mip=0 layer=0 sample=0"
    );
    assert_eq!(parsed["content_divergences"][0]["image"]["aspect"], "depth");
}

#[test]
fn metal_diff_reports_packed_ycbcr_images() {
    let dir = TempDir::new("diff-ycbcr");
    let write = |path: &Path, pixel_format: u32, data: Vec<u8>| {
        let records = vec![
            md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
            md::Record::Device(md::DeviceInfo {
                name: "Apple GPU".to_owned(),
                registry_id: 3,
            }),
            md::Record::Resource {
                id: id(1),
                created: 1,
                resource: md::ResourceDesc {
                    name: "video".to_owned(),
                    kind: md::ResourceKind::Texture(md::TextureDesc {
                        texture_type: layout::TEXTURE_TYPE_2D,
                        pixel_format,
                        width: 4,
                        height: 1,
                        depth: 1,
                        mipmap_level_count: 1,
                        sample_count: 1,
                        array_length: 1,
                        usage: 5,
                        options: 0,
                    }),
                },
            },
            md::Record::FrameBegin(1),
            md::Record::Commands {
                frame: 1,
                commands: Vec::new(),
            },
            md::Record::FrameEnd(1),
            md::Record::Content {
                frame: 1,
                stage: ContentStage::End,
                resource: id(1),
                data,
            },
        ];
        metal_file::write(path, &records).unwrap();
    };
    for (code, left_data, right_data) in [
        (
            240,
            vec![16, 128, 235, 128, 16, 128, 235, 128],
            vec![16, 129, 235, 128, 16, 128, 235, 128],
        ),
        (
            241,
            vec![128, 16, 128, 235, 128, 16, 128, 235],
            vec![129, 16, 128, 235, 128, 16, 128, 235],
        ),
    ] {
        let left = dir.path().join(format!("left-{code}.lcap"));
        let right = dir.path().join(format!("right-{code}.lcap"));
        write(&left, code, left_data);
        write(&right, code, right_data);
        let json = run_command(format!(
            "diff {} {} --content --json",
            quoted(&left),
            quoted(&right)
        ));
        assert_eq!(json.code, 0, "{}", json.text);
        let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
        assert_eq!(parsed["content_count"], 1, "{}", json.text);
        let divergence = &parsed["content_divergences"][0];
        assert_eq!(divergence["slot"], "color mip=0 layer=0 sample=0");
        assert_eq!(divergence["image"]["aspect"], "color");
        assert_eq!(divergence["image"]["extent"], serde_json::json!([4, 1, 1]));
        assert_eq!(divergence["image"]["pixels"], 4);
        assert_eq!(divergence["image"]["differing_pixels"], 2);
        assert_eq!(divergence["image"]["channel_differences"][2]["name"], "b");
        assert_eq!(
            divergence["image"]["channel_differences"][2]["differing"],
            2
        );
    }
}

#[test]
fn metal_stack_reports_event_and_resource_module_offsets() {
    let dir = TempDir::new("stack");
    let capture = dir.path().join("metal.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let event = run_command(format!("stack {quoted_capture} --event 2"));
    assert_eq!(event.code, 0, "{}", event.text);
    assert!(event.text.contains("event 2 stack 1"), "{}", event.text);
    assert!(event.text.contains("metal-app+0x2100"), "{}", event.text);
    let resource = run_command(format!("stack {quoted_capture} --resource 1"));
    assert_eq!(resource.code, 0, "{}", resource.text);
    assert!(
        resource.text.contains("resource 1 stack 1"),
        "{}",
        resource.text
    );
    assert!(
        resource.text.contains("MetalKit+0x4800"),
        "{}",
        resource.text
    );
    let missing = run_command(format!("stack {quoted_capture} --resource 2"));
    assert_ne!(missing.code, 0, "{}", missing.text);
    assert!(
        missing
            .text
            .contains("no call stack recorded for resource 2"),
        "{}",
        missing.text
    );
}

fn write_acceleration_capture(path: &Path) {
    let vertices: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    let indices: Vec<u8> = [0u16, 1, 2]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let instance: Vec<u8> = [
        1.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0, 20.0, 30.0,
    ]
    .into_iter()
    .flat_map(f32::to_le_bytes)
    .chain(0u32.to_le_bytes())
    .chain(255u32.to_le_bytes())
    .chain(0u32.to_le_bytes())
    .chain(0u32.to_le_bytes())
    .collect();
    assert_eq!(instance.len(), 64);
    let primitive = md::AccelerationStructureDescriptor::Primitive(md::PrimitiveDescriptor {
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
    let instance_descriptor =
        md::AccelerationStructureDescriptor::Instance(md::InstanceDescriptor {
            usage: 0,
            form: md::InstanceDescriptorForm::Instance,
            instance_descriptor_type: md::acceleration::INSTANCE_DESCRIPTOR_DEFAULT,
            instance_descriptor_buffer: Some(md::BufferSlice {
                buffer: id(4),
                offset: 0,
            }),
            instance_descriptor_stride: 64,
            count: md::InstanceCount::Direct { count: 1 },
            instanced_acceleration_structures: vec![id(5)],
            resource_structures: Default::default(),
            motion_transforms: None,
            transformation_matrix_layout: md::acceleration::MATRIX_LAYOUT_COLUMN_MAJOR,
        });
    let records = vec![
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
                name: "instances".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: instance.len() as u64,
                    options: 0,
                }),
            },
        },
        md::Record::Resource {
            id: id(5),
            created: 1,
            resource: md::ResourceDesc {
                name: "blas".to_owned(),
                kind: md::ResourceKind::AccelerationStructure(md::AccelerationStructureDesc {
                    size: 1024,
                    descriptor: Some(primitive.clone()),
                }),
            },
        },
        md::Record::Resource {
            id: id(6),
            created: 1,
            resource: md::ResourceDesc {
                name: "tlas".to_owned(),
                kind: md::ResourceKind::AccelerationStructure(md::AccelerationStructureDesc {
                    size: 2048,
                    descriptor: Some(instance_descriptor.clone()),
                }),
            },
        },
        md::Record::Resource {
            id: id(7),
            created: 1,
            resource: md::ResourceDesc {
                name: "tlas-scratch".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 512,
                    options: 0,
                }),
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginAccelerationStructure,
                md::Command::BuildAccelerationStructure {
                    destination: id(5),
                    descriptor: primitive,
                    scratch_buffer: id(3),
                    scratch_offset: 0,
                },
                md::Command::BuildAccelerationStructure {
                    destination: id(6),
                    descriptor: instance_descriptor,
                    scratch_buffer: id(7),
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
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(4),
            data: instance,
        },
    ];
    metal_file::write(path, &records).unwrap();
}

#[test]
fn metal_acceleration_command_inspects_and_exports_scene() {
    let dir = TempDir::new("acceleration");
    let capture = dir.path().join("acceleration.lcap");
    write_acceleration_capture(&capture);
    let quoted_capture = quoted(&capture);
    let report = run_command(format!("acceleration {quoted_capture}"));
    assert_eq!(report.code, 0, "{}", report.text);
    assert!(
        report.text.contains("frame 1 structures 2"),
        "{}",
        report.text
    );
    assert!(
        report.text.contains("structure 5 offset 0 kind bottom"),
        "{}",
        report.text
    );
    assert!(
        report
            .text
            .contains("geometry 0 triangles flags 0 primitives 1"),
        "{}",
        report.text
    );
    assert!(
        report.text.contains("structure 6 offset 0 kind top"),
        "{}",
        report.text
    );
    assert!(
        report
            .text
            .contains("instance 0 blas 5@0 transform 1,0,0,10,0,1,0,20,0,0,1,30 mask 255 custom 0 sbt 0 flags 0"),
        "{}",
        report.text
    );
    let filtered = run_command(format!(
        "acceleration {quoted_capture} --resource 5 --event 2"
    ));
    assert_eq!(filtered.code, 0, "{}", filtered.text);
    assert!(filtered.text.contains("structures 1"), "{}", filtered.text);
    assert!(filtered.text.contains("structure 5"), "{}", filtered.text);
    let missing = run_command(format!("acceleration {quoted_capture} --resource 99"));
    assert_eq!(missing.code, 0, "{}", missing.text);
    assert!(missing.text.contains("structures 0"), "{}", missing.text);
    let obj = dir.path().join("scene.obj");
    let exported = run_command(format!(
        "acceleration {quoted_capture} --out {}",
        quoted(&obj)
    ));
    assert_eq!(exported.code, 0, "{}", exported.text);
    assert!(exported.text.contains("wrote "), "{}", exported.text);
    let text = std::fs::read_to_string(&obj).unwrap();
    assert!(
        text.contains("o structure_6_0_instance_0_blas_5_0"),
        "{text}"
    );
    assert!(text.contains("v 10 20 30"), "{text}");
    assert!(text.contains("v 11 20 30"), "{text}");
    assert!(text.contains("v 10 21 30"), "{text}");
    assert!(text.contains("f 1 2 3"), "{text}");
    let resources = run_command(format!(
        "resources {quoted_capture} --kind acceleration-structure"
    ));
    assert_eq!(resources.code, 0, "{}", resources.text);
    assert!(
        resources
            .text
            .contains("resource 5 kind acceleration-structure size 1KiB descriptor primitive geometries 1 triangles 1 boxes 0 name blas"),
        "{}",
        resources.text
    );
    assert!(
        resources
            .text
            .contains("resource 6 kind acceleration-structure size 2KiB descriptor instance instances 1 structures 1 name tlas"),
        "{}",
        resources.text
    );
    let events = run_command(format!("events {quoted_capture}"));
    assert_eq!(events.code, 0, "{}", events.text);
    assert!(
        events
            .text
            .contains("event 2 build-acceleration-structure #5 scratch #3@0"),
        "{}",
        events.text
    );
    let usage = run_command(format!("usage {quoted_capture} 5"));
    assert_eq!(usage.code, 0, "{}", usage.text);
    assert!(usage.text.contains("write"), "{}", usage.text);
    let content = run_command(format!(
        "content {quoted_capture} --resource 5 --out {}",
        quoted(&obj)
    ));
    assert_ne!(content.code, 0);
    assert!(
        content.text.contains("acceleration structure"),
        "{}",
        content.text
    );
}

fn write_motion_acceleration_capture(path: &Path) {
    let keyframe0: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    let keyframe1: Vec<u8> = [5.0f32, 0.0, 0.0, 6.0, 0.0, 0.0, 5.0, 1.0, 0.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    let mut instance_descriptor = Vec::new();
    for value in [
        1.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0, 20.0, 30.0,
    ] {
        instance_descriptor.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0u32, 255, 0, 3] {
        instance_descriptor.extend_from_slice(&value.to_le_bytes());
    }
    instance_descriptor.extend_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
    assert_eq!(instance_descriptor.len(), 72);
    let mut indirect_motion_descriptor = Vec::new();
    for value in [0u32, 255, 0, 5] {
        indirect_motion_descriptor.extend_from_slice(&value.to_le_bytes());
    }
    indirect_motion_descriptor.extend_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
    for value in [0u32, 2, 0, 1] {
        indirect_motion_descriptor.extend_from_slice(&value.to_le_bytes());
    }
    indirect_motion_descriptor.extend_from_slice(&0.0f32.to_le_bytes());
    indirect_motion_descriptor.extend_from_slice(&1.0f32.to_le_bytes());
    assert_eq!(indirect_motion_descriptor.len(), 48);
    let mut motion_transforms = Vec::new();
    for translation in [[0.0f32, 0.0, 0.0], [1.0, 2.0, 3.0]] {
        for value in [
            1.0f32,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0,
            0.0,
            1.0,
            translation[0],
            translation[1],
            translation[2],
        ] {
            motion_transforms.extend_from_slice(&value.to_le_bytes());
        }
    }
    assert_eq!(motion_transforms.len(), 96);
    let primitive = md::AccelerationStructureDescriptor::Primitive(md::PrimitiveDescriptor {
        usage: 1,
        motion_start_border_mode: 0,
        motion_end_border_mode: 1,
        motion_start_time_bits: 0.0f32.to_bits(),
        motion_end_time_bits: 1.0f32.to_bits(),
        motion_keyframe_count: 2,
        geometries: vec![md::GeometryDescriptor {
            intersection_function_table_offset: 0,
            opaque: false,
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
                        offset: 0,
                    },
                ],
                vertex_stride: 12,
                vertex_format: md::acceleration::VERTEX_FORMAT_FLOAT3,
                index_buffer: None,
                index_type: md::acceleration::INDEX_TYPE_UINT16,
                triangle_count: 1,
                transformation_matrix: None,
                transformation_matrix_layout: md::acceleration::MATRIX_LAYOUT_COLUMN_MAJOR,
            }),
        }],
    });
    let indirect_instance = md::AccelerationStructureDescriptor::Instance(md::InstanceDescriptor {
        usage: 0,
        form: md::InstanceDescriptorForm::Instance,
        instance_descriptor_type: md::acceleration::INSTANCE_DESCRIPTOR_INDIRECT,
        instance_descriptor_buffer: Some(md::BufferSlice {
            buffer: id(4),
            offset: 0,
        }),
        instance_descriptor_stride: 72,
        count: md::InstanceCount::Direct { count: 1 },
        instanced_acceleration_structures: vec![id(5)],
        resource_structures: [(0x1122_3344_5566_7788u64, id(5))].into_iter().collect(),
        motion_transforms: None,
        transformation_matrix_layout: md::acceleration::MATRIX_LAYOUT_COLUMN_MAJOR,
    });
    let indirect_motion_instance =
        md::AccelerationStructureDescriptor::Instance(md::InstanceDescriptor {
            usage: 0,
            form: md::InstanceDescriptorForm::IndirectInstance,
            instance_descriptor_type: md::acceleration::INSTANCE_DESCRIPTOR_INDIRECT_MOTION,
            instance_descriptor_buffer: Some(md::BufferSlice {
                buffer: id(11),
                offset: 0,
            }),
            instance_descriptor_stride: 48,
            count: md::InstanceCount::Indirect {
                max_count: 2,
                buffer: Some(md::BufferSlice {
                    buffer: id(7),
                    offset: 0,
                }),
            },
            instanced_acceleration_structures: Vec::new(),
            resource_structures: [(0x1122_3344_5566_7788u64, id(5))].into_iter().collect(),
            motion_transforms: Some(md::MotionTransformDescriptor {
                buffer: Some(md::BufferSlice {
                    buffer: id(8),
                    offset: 0,
                }),
                count: 2,
                transform_type: md::acceleration::MOTION_TRANSFORM_PACKED_FLOAT4X3,
                stride: 48,
                count_buffer: Some(md::BufferSlice {
                    buffer: id(9),
                    offset: 0,
                }),
            }),
            transformation_matrix_layout: md::acceleration::MATRIX_LAYOUT_COLUMN_MAJOR,
        });
    let resource = |id: u32, name: &str, kind: md::ResourceKind| md::Record::Resource {
        id: ObjectId::from_raw(id),
        created: 1,
        resource: md::ResourceDesc {
            name: name.to_owned(),
            kind,
        },
    };
    let buffer = |length: u64| md::ResourceKind::Buffer(md::BufferDesc { length, options: 0 });
    let content = |resource: u32, data: Vec<u8>| md::Record::Content {
        frame: 1,
        stage: ContentStage::End,
        resource: ObjectId::from_raw(resource),
        data,
    };
    let records = vec![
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
        resource(1, "keyframe0", buffer(keyframe0.len() as u64)),
        resource(2, "keyframe1", buffer(keyframe1.len() as u64)),
        resource(3, "scratch", buffer(256)),
        resource(4, "instances", buffer(72)),
        resource(
            5,
            "blas-motion",
            md::ResourceKind::AccelerationStructure(md::AccelerationStructureDesc {
                size: 1024,
                descriptor: Some(primitive.clone()),
            }),
        ),
        resource(
            6,
            "tlas-indirect",
            md::ResourceKind::AccelerationStructure(md::AccelerationStructureDesc {
                size: 2048,
                descriptor: Some(indirect_instance.clone()),
            }),
        ),
        resource(7, "instance-count", buffer(4)),
        resource(8, "motion-transforms", buffer(96)),
        resource(9, "motion-transform-count", buffer(4)),
        resource(
            10,
            "tlas-indirect-motion",
            md::ResourceKind::AccelerationStructure(md::AccelerationStructureDesc {
                size: 2048,
                descriptor: Some(indirect_motion_instance.clone()),
            }),
        ),
        resource(11, "motion-instances", buffer(48)),
        resource(12, "tlas-scratch", buffer(512)),
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginAccelerationStructure,
                md::Command::BuildAccelerationStructure {
                    destination: id(5),
                    descriptor: primitive,
                    scratch_buffer: id(3),
                    scratch_offset: 0,
                },
                md::Command::BuildAccelerationStructure {
                    destination: id(6),
                    descriptor: indirect_instance,
                    scratch_buffer: id(12),
                    scratch_offset: 0,
                },
                md::Command::BuildAccelerationStructure {
                    destination: id(10),
                    descriptor: indirect_motion_instance,
                    scratch_buffer: id(12),
                    scratch_offset: 256,
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
        content(1, keyframe0),
        content(2, keyframe1),
        content(4, instance_descriptor),
        content(7, 1u32.to_le_bytes().to_vec()),
        content(8, motion_transforms),
        content(9, 2u32.to_le_bytes().to_vec()),
        content(11, indirect_motion_descriptor),
    ];
    metal_file::write(path, &records).unwrap();
}

#[test]
fn metal_motion_and_indirect_acceleration_capture_reports_and_exports() {
    let dir = TempDir::new("motion-acceleration");
    let capture = dir.path().join("motion.lcap");
    write_motion_acceleration_capture(&capture);
    let quoted_capture = quoted(&capture);
    let validate = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validate.code, 0, "{}", validate.text);
    let report = run_command(format!("acceleration {quoted_capture}"));
    assert_eq!(report.code, 0, "{}", report.text);
    assert!(
        report.text.contains("frame 1 structures 3"),
        "{}",
        report.text
    );
    assert!(
        report.text.contains(
            "geometry 0 triangles flags 0 primitives 1 vertices 1@0,2@0 format R32G32B32_SFLOAT stride 12"
        ),
        "{}",
        report.text
    );
    assert!(report.text.contains("keyframes 2"), "{}", report.text);
    assert!(
        report.text.contains(
            "instance 0 blas 5@0 transform 1,0,0,10,0,1,0,20,0,0,1,30 mask 255 custom 3 sbt 0 flags 0"
        ),
        "{}",
        report.text
    );
    assert!(
        report.text.contains(
            "instance 0 blas 5@0 transform 1,0,0,0,0,1,0,0,0,0,1,0 mask 255 custom 5 sbt 0 flags 0 motion-keyframes 2 motion-range 0 1 0 1"
        ),
        "{}",
        report.text
    );
    let resources = run_command(format!(
        "resources {quoted_capture} --kind acceleration-structure"
    ));
    assert_eq!(resources.code, 0, "{}", resources.text);
    assert!(
        resources
            .text
            .contains("resource 5 kind acceleration-structure size 1KiB descriptor primitive geometries 1 triangles 1 boxes 0 keyframes 2 name blas-motion"),
        "{}",
        resources.text
    );
    assert!(
        resources
            .text
            .contains("resource 10 kind acceleration-structure size 2KiB descriptor instance instances max 2 structures 1 motion 2 name tlas-indirect-motion"),
        "{}",
        resources.text
    );
    let obj = dir.path().join("motion.obj");
    let exported = run_command(format!(
        "acceleration {quoted_capture} --out {}",
        quoted(&obj)
    ));
    assert_eq!(exported.code, 0, "{}", exported.text);
    let text = std::fs::read_to_string(&obj).unwrap();
    assert!(
        text.contains("o structure_6_0_instance_0_blas_5_0_geometry_0_keyframe_0"),
        "{text}"
    );
    assert!(
        text.contains("o structure_6_0_instance_0_blas_5_0_geometry_0_keyframe_1"),
        "{text}"
    );
    assert!(
        text.contains("o structure_10_0_instance_0_blas_5_0_motion_0_geometry_0_keyframe_0"),
        "{text}"
    );
    assert!(
        text.contains("o structure_10_0_instance_0_blas_5_0_motion_1_geometry_0_keyframe_1"),
        "{text}"
    );
    assert!(text.contains("v 10 20 30"), "{text}");
    assert!(text.contains("v 15 20 30"), "{text}");
    assert!(text.contains("v 6 2 3"), "{text}");
    let filtered = run_command(format!("acceleration {quoted_capture} --resource 10"));
    assert_eq!(filtered.code, 0, "{}", filtered.text);
    assert!(filtered.text.contains("structures 1"), "{}", filtered.text);
    assert!(
        filtered.text.contains("motion-keyframes 2"),
        "{}",
        filtered.text
    );
}

fn write_mtl4_capture(path: &Path) {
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
                    length: 16,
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
                data: b"source".to_vec(),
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
                name: "main".to_owned(),
            },
        },
        md::Record::BinaryFunction {
            id: id(7),
            binary: md::BinaryFunction {
                name: "linked".to_owned(),
                function: id(4),
                options: 2,
            },
        },
        md::Record::RenderPipeline {
            id: id(5),
            pipeline: md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
                vertex_function: id(4),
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
                support_indirect_command_buffers: true,
                color_attachment_mapping_state: 0,
                tessellation: None,
            }),
        },
        md::Record::ComputePipeline {
            id: id(6),
            desc: md::ComputePipelineDesc { function: id(4) },
        },
        md::Record::PipelineLinking {
            pipeline: id(5),
            linking: md::PipelineLinkingDesc::DynamicRender {
                vertex: Some(Box::new(md::StageLinkingDesc {
                    max_call_stack_depth: 4,
                    binary_functions: vec![id(7)],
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
        md::Record::ArgumentTable {
            id: id(10),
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
                md::Command::BeginRenderPass(md::RenderPassDesc {
                    color_attachments: vec![Some(md::RenderPassAttachment {
                        texture: id(2),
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
                    render_target_array_length: 1,
                    default_raster_sample_count: 1,
                    visibility_result_buffer: None,
                    encoder_options: 0,
                    support_color_attachment_mapping: false,
                }),
                md::Command::SetRenderPipelineState(Some(id(5))),
                md::Command::SetRenderArgumentTable {
                    stages: 1,
                    table: id(10),
                },
                md::Command::SetArgumentTableState {
                    table: id(10),
                    state: md::ArgumentTableState {
                        buffers: vec![(
                            0,
                            md::ArgumentBufferBinding::Address {
                                buffer: id(1),
                                offset: 4,
                                attribute_stride: None,
                            },
                        )],
                        textures: vec![(0, Some(id(2)))],
                        samplers: Vec::new(),
                    },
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
                md::Command::SetComputePipelineState(Some(id(6))),
                md::Command::SetComputeArgumentTable(Some(id(10))),
                md::Command::SetArgumentTableState {
                    table: id(10),
                    state: md::ArgumentTableState {
                        buffers: vec![(0, md::ArgumentBufferBinding::Resource { resource: id(1) })],
                        textures: Vec::new(),
                        samplers: Vec::new(),
                    },
                },
                md::Command::DispatchThreadgroups {
                    groups: [1, 1, 1],
                    threads_per_threadgroup: [1, 1, 1],
                },
                md::Command::SetThreadgroupMemoryLength {
                    length: 256,
                    index: 0,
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
            stage: ContentStage::End,
            resource: id(1),
            data: vec![1; 16],
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(2),
            data: vec![2; 16],
        },
    ];
    metal_file::write(path, &records).unwrap();
}

#[test]
fn metal4_argument_table_binds_indirect_command_buffer() {
    let dir = TempDir::new("mtl4-icb");
    let capture = dir.path().join("icb.lcap");
    let records = vec![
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
                name: "icb".to_owned(),
                kind: md::ResourceKind::IndirectCommandBuffer(md::IndirectCommandBufferDesc {
                    command_types: 1,
                    inherit_pipeline_state: false,
                    inherit_buffers: false,
                    inherit_depth_stencil_state: false,
                    inherit_depth_bias: false,
                    inherit_depth_clip_mode: false,
                    inherit_cull_mode: false,
                    inherit_front_facing_winding: false,
                    inherit_triangle_fill_mode: false,
                    max_command_count: 4,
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
                }),
            },
        },
        md::Record::Library {
            id: id(2),
            library: md::Library {
                source: true,
                data: b"kernel void producer() {}".to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(3),
            function: md::Function {
                library: id(2),
                name: "producer".to_owned(),
            },
        },
        md::Record::ComputePipeline {
            id: id(4),
            desc: md::ComputePipelineDesc { function: id(3) },
        },
        md::Record::ArgumentTable {
            id: id(5),
            desc: md::ArgumentTableDesc {
                max_buffer_bind_count: 1,
                max_texture_bind_count: 0,
                max_sampler_state_bind_count: 0,
                initialize_bindings: true,
                support_attribute_strides: false,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginCompute,
                md::Command::SetComputePipelineState(Some(id(4))),
                md::Command::SetComputeArgumentTable(Some(id(5))),
                md::Command::SetArgumentTableState {
                    table: id(5),
                    state: md::ArgumentTableState {
                        buffers: vec![(0, md::ArgumentBufferBinding::Resource { resource: id(1) })],
                        textures: Vec::new(),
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
    metal_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let events = run_command(format!("events {quoted_capture}"));
    assert_eq!(events.code, 0, "{}", events.text);
    assert!(
        events
            .text
            .contains("argument-table-state #5 buffers 1 textures 0 samplers 0"),
        "{}",
        events.text
    );
    let draw = run_command(format!("draw {quoted_capture} 5"));
    assert_eq!(draw.code, 0, "{}", draw.text);
    assert!(draw.text.contains("pipeline-compute"), "{}", draw.text);
    assert!(
        draw.text
            .contains("indirect-command-buffer compute 0 resource #1"),
        "{}",
        draw.text
    );
    assert!(draw.text.contains("event-resources 1"), "{}", draw.text);
    let usage = run_command(format!("usage {quoted_capture} 1"));
    assert_eq!(usage.code, 0, "{}", usage.text);
    assert!(
        usage.text.contains("resource 1 indirect-command-buffer"),
        "{}",
        usage.text
    );
    assert!(
        usage.text.contains("5 read-write dispatch-threadgroups"),
        "{}",
        usage.text
    );
    let validate = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validate.code, 0, "{}", validate.text);
    assert!(
        validate.text.contains("argumentTables 1"),
        "{}",
        validate.text
    );
}

#[test]
fn metal4_argument_table_capture_reports_state_and_validation() {
    let dir = TempDir::new("mtl4");
    let capture = dir.path().join("metal4.lcap");
    write_mtl4_capture(&capture);
    let quoted_capture = quoted(&capture);
    let summary = run_command(format!("summary {quoted_capture}"));
    assert_eq!(summary.code, 0, "{}", summary.text);
    assert!(
        summary.text.contains("argumentTables 1"),
        "{}",
        summary.text
    );
    assert!(
        summary.text.contains("frame 1 commands 13"),
        "{}",
        summary.text
    );
    assert!(
        summary.text.contains("binaryFunctions 1"),
        "{}",
        summary.text
    );
    let shaders = run_command(format!("shaders {quoted_capture}"));
    assert_eq!(shaders.code, 0, "{}", shaders.text);
    assert!(shaders.text.contains("4:main"), "{}", shaders.text);
    let events = run_command(format!("events {quoted_capture}"));
    assert_eq!(events.code, 0, "{}", events.text);
    assert!(
        events.text.contains("render-argument-table #10 stages 0x1"),
        "{}",
        events.text
    );
    assert!(
        events
            .text
            .contains("argument-table-state #10 buffers 1 textures 1 samplers 0"),
        "{}",
        events.text
    );
    assert!(
        events.text.contains("threadgroup-memory 0 length 256"),
        "{}",
        events.text
    );
    let draws = run_command(format!("events {quoted_capture} --draws"));
    assert!(
        draws.text.contains("event 5 draw primitives 3"),
        "{}",
        draws.text
    );
    assert!(
        draws.text.contains("event 11 dispatch-threadgroups"),
        "{}",
        draws.text
    );
    let draw = run_command(format!("draw {quoted_capture} 5"));
    assert_eq!(draw.code, 0, "{}", draw.text);
    assert!(draw.text.contains("pipeline-render"), "{}", draw.text);
    assert!(
        draw.text.contains("vertex-buffer 0 resource 1 offset 4"),
        "{}",
        draw.text
    );
    let validate = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validate.code, 0, "{}", validate.text);
    assert!(
        validate.text.contains("argumentTables 1"),
        "{}",
        validate.text
    );
}

#[test]
fn metal_metadata_library_and_suspended_pass_reports_fall_back_cleanly() {
    let dir = TempDir::new("metadata-suspend");
    let metadata_capture = dir.path().join("metadata.lcap");
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        md::Record::Library {
            id: id(3),
            library: md::Library {
                source: false,
                data: Vec::new(),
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
                name: "main".to_owned(),
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: Vec::new(),
        },
        md::Record::FrameEnd(1),
    ];
    metal_file::write(&metadata_capture, &records).unwrap();
    let quoted_metadata = quoted(&metadata_capture);
    let shaders = run_command(format!("shaders {quoted_metadata}"));
    assert_eq!(shaders.code, 0, "{}", shaders.text);
    assert!(
        shaders.text.contains("library:3 metadata 0 4:main"),
        "{}",
        shaders.text
    );
    let reflection = run_command(format!("reflection {quoted_metadata}"));
    assert_eq!(reflection.code, 0, "{}", reflection.text);
    assert!(
        reflection.text.contains("no embedded source or metallib"),
        "{}",
        reflection.text
    );
    let dump = dir.path().join("metadata-dump");
    let dumped = run_command(format!(
        "shaders {quoted_metadata} --dump {}",
        quoted(&dump)
    ));
    assert_eq!(dumped.code, 1, "{}", dumped.text);
    assert!(
        dumped.text.contains("no shader source or metallib to dump"),
        "{}",
        dumped.text
    );
    let found = run_command(format!("shaders {quoted_metadata} --find main"));
    assert_eq!(found.code, 0, "{}", found.text);
    assert!(found.text.contains("matches 0"), "{}", found.text);
    let disassembled = run_command(format!(
        "shaders {quoted_metadata} --disassemble {}",
        quoted(&dump)
    ));
    assert_eq!(disassembled.code, 1, "{}", disassembled.text);
    assert!(
        disassembled
            .text
            .contains("no metallib libraries to disassemble"),
        "{}",
        disassembled.text
    );

    let suspended_capture = dir.path().join("suspended.lcap");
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
    let pass = |encoder_options| md::RenderPassDesc {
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
        render_target_width: 0,
        render_target_height: 0,
        render_target_array_length: 0,
        default_raster_sample_count: 0,
        visibility_result_buffer: None,
        encoder_options,
        support_color_attachment_mapping: false,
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
                md::Command::BeginRenderPass(pass(md::RENDER_ENCODER_OPTION_SUSPENDING)),
                md::Command::EndEncoding,
                md::Command::BeginRenderPass(pass(md::RENDER_ENCODER_OPTION_RESUMING)),
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
    ];
    metal_file::write(&suspended_capture, &records).unwrap();
    let suspended = run_command(format!("events {}", quoted(&suspended_capture)));
    assert_eq!(suspended.code, 0, "{}", suspended.text);
    assert!(
        suspended
            .text
            .contains("begin-render-pass colors 1 depth none stencil none options 0x1"),
        "{}",
        suspended.text
    );
    assert!(
        suspended
            .text
            .contains("begin-render-pass colors 1 depth none stencil none options 0x2"),
        "{}",
        suspended.text
    );
}

fn write_machine_learning_capture(path: &Path) {
    let records = vec![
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
            id: id(3),
            created: 1,
            resource: md::ResourceDesc {
                name: "output".to_owned(),
                kind: md::ResourceKind::Tensor(md::TensorDesc {
                    dimensions: vec![2, 4],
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
                name: "placed".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 64,
                    options: 0,
                }),
            },
        },
        md::Record::HeapPlacement {
            resource: id(4),
            heap: id(1),
            offset: Some(512),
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
                            (0, md::ArgumentBufferBinding::Resource { resource: id(2) }),
                            (1, md::ArgumentBufferBinding::Resource { resource: id(3) }),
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
                    source: id(2),
                    source_origin: vec![0, 0],
                    source_dimensions: vec![4, 2],
                    destination: id(3),
                    destination_origin: vec![0, 0],
                    destination_dimensions: vec![2, 4],
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(2),
            data: (0..16).collect(),
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(3),
            data: (16..32).collect(),
        },
    ];
    metal_file::write(path, &records).unwrap();
}

#[test]
fn metal_capture_reports_machine_learning_resources_pipelines_and_content() {
    let dir = TempDir::new("machine-learning");
    let capture = dir.path().join("machine-learning.lcap");
    write_machine_learning_capture(&capture);
    let quoted_capture = quoted(&capture);

    let summary = run_command(format!("summary {quoted_capture}"));
    assert_eq!(summary.code, 0, "{}", summary.text);
    assert!(
        summary.text.contains("machineLearningPipelines 1"),
        "{}",
        summary.text
    );
    assert!(
        summary.text.contains("heapPlacements 1"),
        "{}",
        summary.text
    );
    assert!(summary.text.contains("resources 4"), "{}", summary.text);

    let resources = run_command(format!("resources {quoted_capture}"));
    assert_eq!(resources.code, 0, "{}", resources.text);
    assert!(
        resources
            .text
            .contains("resource 1 kind heap size 4KiB type 1"),
        "{}",
        resources.text
    );
    assert!(
        resources
            .text
            .contains("resource 2 kind tensor dimensions 4x2 strides 1x4 dataType float16 (16) usage 0x5 options 0x0 name input"),
        "{}",
        resources.text
    );
    let tensors = run_command(format!("resources {quoted_capture} --kind tensor"));
    assert_eq!(tensors.code, 0, "{}", tensors.text);
    assert!(tensors.text.contains("resource 2 kind tensor"));
    assert!(tensors.text.contains("resource 3 kind tensor"));
    assert!(!tensors.text.contains("resource 1 kind heap"));

    let events = run_command(format!("events {quoted_capture}"));
    assert_eq!(events.code, 0, "{}", events.text);
    for expected in [
        "event 1 begin-machine-learning",
        "event 2 machine-learning-pipeline #7",
        "event 3 machine-learning-argument-table #8",
        "event 4 argument-table-state #8 buffers 2 textures 0 samplers 0",
        "event 5 dispatch-network heap #1",
        "event 6 end-encoding",
        "event 7 begin-compute",
        "event 8 copy-tensor #2 origin 0x0 dims 4x2 -> #3 origin 0x0 dims 2x4",
    ] {
        assert!(
            events.text.contains(expected),
            "missing {expected:?} in {}",
            events.text
        );
    }
    let draws = run_command(format!("events {quoted_capture} --draws"));
    assert!(
        draws.text.contains("event 5 dispatch-network heap #1"),
        "{}",
        draws.text
    );

    let pipelines = run_command(format!("pipelines {quoted_capture}"));
    assert_eq!(pipelines.code, 0, "{}", pipelines.text);
    assert!(
        pipelines.text.contains(
            "7 machine-learning function=6:ml heapSize=2048 inputs=0=4x2 bindings=0:37:input:float16:4x2:read,1:37:output:float16:2x4:write"
        ),
        "{}",
        pipelines.text
    );

    let usage = run_command(format!("usage {quoted_capture} 2"));
    assert_eq!(usage.code, 0, "{}", usage.text);
    assert!(
        usage.text.contains("5 read dispatch-network heap #1"),
        "{}",
        usage.text
    );
    let usage = run_command(format!("usage {quoted_capture} 3"));
    assert_eq!(usage.code, 0, "{}", usage.text);
    assert!(
        usage.text.contains("5 write dispatch-network heap #1"),
        "{}",
        usage.text
    );

    let tensor_out = dir.path().join("tensor.raw");
    let content = run_command(format!(
        "content {quoted_capture} --resource 2 --out {}",
        quoted(&tensor_out)
    ));
    assert_eq!(content.code, 0, "{}", content.text);
    assert!(content.text.contains("16B tensor"), "{}", content.text);
    assert_eq!(
        std::fs::read(&tensor_out).unwrap(),
        (0..16_u8).collect::<Vec<_>>()
    );
    let stats = run_command(format!("stats {quoted_capture} --resource 3"));
    assert_eq!(stats.code, 0, "{}", stats.text);
    assert!(
        stats
            .text
            .contains("resource 3 tensor output stage=end bytes=16B"),
        "{}",
        stats.text
    );
    assert!(
        stats
            .text
            .contains("min=16 max=31 mean=23.5 nonzero=16 distinct=16"),
        "{}",
        stats.text
    );

    let validate = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validate.code, 0, "{}", validate.text);
    assert!(
        validate.text.contains("machineLearningPipelines 1"),
        "{}",
        validate.text
    );
}

#[test]
fn metal_blit_texture_copy_and_mipmap_commands_report_and_validate() {
    let dir = TempDir::new("blit-copies");
    let capture = dir.path().join("metal.lcap");
    let mut records = capture_records();
    for record in &mut records {
        if let md::Record::Commands { commands, .. } = record {
            commands.extend([
                md::Command::BeginBlit,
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
                    destination_level: 0,
                    destination_origin: [1, 1, 0],
                    options: 2,
                },
                md::Command::CopyTextureToTexture {
                    source: id(2),
                    source_slice: 0,
                    source_level: 0,
                    source_origin: [0, 0, 0],
                    source_size: [1, 1, 1],
                    destination: id(2),
                    destination_slice: 0,
                    destination_level: 0,
                    destination_origin: [0, 0, 0],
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
                    level_count: 1,
                },
                md::Command::GenerateMipmaps { texture: id(2) },
                md::Command::PushDebugGroup {
                    label: "post-copy".to_owned(),
                },
                md::Command::PopDebugGroup,
                md::Command::EndEncoding,
            ]);
        }
    }
    metal_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let events = run_command(format!("events {quoted_capture}"));
    assert_eq!(events.code, 0, "{}", events.text);
    for expected in [
        "event 7 begin-blit",
        "event 8 copy-texture-to-buffer #2@0:0 origin 0,0,0 size 1,1,1 -> #1@0 row 4 image 0 options 1",
        "event 9 copy-buffer-to-texture #1@0 row 4 image 0 size 1,1,1 -> #2@0:0 origin 1,1,0 options 2",
        "event 10 copy-texture #2@0:0 origin 0,0,0 size 1,1,1 -> #2@0:0 origin 0,0,0",
        "event 11 copy-texture #2 -> #2",
        "event 12 copy-texture-slices #2@0:0 -> #2@0:0 slices 1 levels 1",
        "event 13 generate-mipmaps #2",
        "event 14 push-debug-group \"post-copy\"",
        "event 15 pop-debug-group",
        "event 16 end-encoding",
    ] {
        assert!(
            events.text.contains(expected),
            "missing {expected:?} in {}",
            events.text
        );
    }
    let usage = run_command(format!("usage {quoted_capture} 2"));
    assert_eq!(usage.code, 0, "{}", usage.text);
    for expected in [
        "10 read-write copy-texture #2@0:0 origin 0,0,0 size 1,1,1 -> #2@0:0 origin 0,0,0",
        "12 read-write copy-texture-slices #2@0:0 -> #2@0:0 slices 1 levels 1",
        "13 read-write generate-mipmaps #2",
    ] {
        assert!(
            usage.text.contains(expected),
            "missing {expected:?} in {}",
            usage.text
        );
    }
    let validate = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validate.code, 0, "{}", validate.text);
}

#[test]
fn metal_texel_decodes_points_and_regions_as_text_and_json() {
    let dir = TempDir::new("texel");
    let capture = dir.path().join("metal.lcap");
    write_capture(&capture);
    let path = quoted(&capture);

    let point = run_command(format!("texel {path} --resource 2 --x 1 --y 0"));
    assert_eq!(point.code, 0, "{}", point.text);
    assert!(
        point
            .text
            .contains("texel frame=1 resource=2 texture2d renamed stage=end"),
        "{}",
        point.text
    );
    assert!(point.text.contains("extent=2x2x1"), "{}", point.text);
    assert!(
        point
            .text
            .contains("sample x=1 y=0 channels=4 value=(0.13,0.16,0.19,0.22) bytes=20283038"),
        "{}",
        point.text
    );

    let region = run_command(format!("texel {path} --resource 2 --region 0 0 2 1 --json"));
    assert_eq!(region.code, 0, "{}", region.text);
    let parsed: serde_json::Value = serde_json::from_str(&region.text).unwrap();
    assert_eq!(parsed["resource"], 2);
    assert_eq!(parsed["kind"], "texture2d");
    assert_eq!(parsed["name"], "renamed");
    assert_eq!(parsed["stage"], "end");
    assert_eq!(parsed["format"], "VK_FORMAT_R8G8B8A8_UNORM");
    assert_eq!(parsed["aspect"], "color");
    assert_eq!(parsed["extent"], serde_json::json!([2, 2, 1]));
    assert_eq!(parsed["region"]["width"], 2);
    assert_eq!(parsed["samples"].as_array().unwrap().len(), 2);
    assert_eq!(parsed["samples"][0]["bytes"], "00081018");
    assert_eq!(parsed["samples"][1]["bytes"], "20283038");

    let outside = run_command(format!("texel {path} --resource 2 --region 1 0 2 1"));
    assert_eq!(outside.code, 1, "{}", outside.text);
    assert!(
        outside
            .text
            .contains("exceeds the selected subresource extent"),
        "{}",
        outside.text
    );
    let missing = run_command(format!("texel {path} --resource 2"));
    assert_eq!(missing.code, 1, "{}", missing.text);
    assert!(
        missing
            .text
            .contains("specify --x X --y Y or --region X Y W H"),
        "{}",
        missing.text
    );
    let buffer = run_command(format!("texel {path} --resource 1 --x 0 --y 0"));
    assert_eq!(buffer.code, 1, "{}", buffer.text);
    assert!(
        buffer.text.contains("not a texture and has no texels"),
        "{}",
        buffer.text
    );
}

#[test]
fn metal_state_diff_compares_draw_events_and_cross_capture_identity() {
    let dir = TempDir::new("state-diff");
    let capture = dir.path().join("metal.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);

    let identical = run_command(format!("state-diff {quoted_capture} 4 4"));
    assert_eq!(identical.code, 0, "{}", identical.text);
    assert!(
        identical.text.starts_with("state-diff identical=1"),
        "{}",
        identical.text
    );

    let different = run_command(format!("state-diff {quoted_capture} 4 5"));
    assert_eq!(different.code, 0, "{}", different.text);
    assert!(
        different.text.starts_with(
            "state-diff identical=0 left-frame=1 left-event=4 right-frame=1 right-event=5"
        ),
        "{}",
        different.text
    );
    assert!(
        different
            .text
            .contains("difference category=state field=command left=\"draw primitives 3"),
        "{}",
        different.text
    );
    assert!(
        different.text.contains(
            "difference category=binding field=resources[0] left=<absent> right=\"buffer:\\\"buffer\\\"#0\""
        ),
        "{}",
        different.text
    );

    let json = run_command(format!("state-diff {quoted_capture} 4 5 --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["identical"], false);
    assert!(parsed["total"].as_u64().unwrap() > 0);
    assert_eq!(parsed["differences"][0]["field"], "command");

    let failed = run_command(format!(
        "state-diff {quoted_capture} 4 5 --fail-on-difference"
    ));
    assert_eq!(failed.code, 3, "{}", failed.text);
    assert!(failed.text.contains("the events differ"), "{}", failed.text);

    let cross = run_command(format!(
        "state-diff {quoted_capture} 4 4 --right-capture {quoted_capture} --json"
    ));
    assert_eq!(cross.code, 0, "{}", cross.text);
    let parsed: serde_json::Value = serde_json::from_str(&cross.text).unwrap();
    assert_eq!(parsed["identical"], true);

    let missing = run_command(format!("state-diff {quoted_capture} 4 99"));
    assert_eq!(missing.code, 1, "{}", missing.text);
    assert!(missing.text.contains("has no event 99"), "{}", missing.text);
}

#[test]
fn metal_state_diff_normalizes_independent_capture_identity() {
    let dir = TempDir::new("state-diff-identity");
    let left = dir.path().join("left.lcap");
    let right = dir.path().join("right.lcap");
    let different = dir.path().join("different.lcap");
    write_capture_with(&left, 0, 3);
    write_capture_with(&right, 100, 3);
    write_capture_with(&different, 0, 6);
    let left_path = quoted(&left);
    let right_path = quoted(&right);
    let different_path = quoted(&different);

    for event in [4, 5] {
        let identical = run_command(format!(
            "state-diff {left_path} {event} {event} --right-capture {right_path} --json"
        ));
        assert_eq!(identical.code, 0, "{}", identical.text);
        let parsed: serde_json::Value = serde_json::from_str(&identical.text).unwrap();
        assert_eq!(
            parsed["identical"], true,
            "event {event}: {}",
            identical.text
        );
    }
    let changed = run_command(format!(
        "state-diff {left_path} 4 4 --right-capture {different_path}"
    ));
    assert_eq!(changed.code, 0, "{}", changed.text);
    assert!(
        changed.text.starts_with("state-diff identical=0"),
        "{}",
        changed.text
    );
    assert!(
        changed
            .text
            .contains("difference category=state field=command"),
        "{}",
        changed.text
    );
}

#[test]
fn metal_draw_reports_viewport_raster_blend_depth_stencil_and_diff() {
    let dir = TempDir::new("draw-state");
    let capture = dir.path().join("metal.lcap");
    let texture = md::TextureDesc {
        texture_type: layout::TEXTURE_TYPE_2D,
        pixel_format: 70,
        width: 64,
        height: 32,
        depth: 1,
        mipmap_level_count: 1,
        sample_count: 1,
        array_length: 1,
        usage: 5,
        options: 0,
    };
    let stencil = md::StencilDesc {
        stencil_compare_function: 2,
        stencil_failure_operation: 0,
        depth_failure_operation: 0,
        depth_stencil_pass_operation: 2,
        read_mask: 0xff,
        write_mask: 0xff,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: id(2),
            created: 1,
            resource: md::ResourceDesc {
                name: "target".to_owned(),
                kind: md::ResourceKind::Texture(texture),
            },
        },
        md::Record::Library {
            id: id(3),
            library: md::Library {
                source: true,
                data: b"source".to_vec(),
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
                name: "main".to_owned(),
            },
        },
        md::Record::RenderPipeline {
            id: id(5),
            pipeline: md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
                vertex_function: id(4),
                fragment_function: None,
                vertex_descriptor: None,
                color_attachments: vec![Some(md::ColorAttachmentDesc {
                    pixel_format: 70,
                    blending_state: md::BLEND_STATE_ENABLED,
                    source_rgb_blend_factor: 4,
                    destination_rgb_blend_factor: 5,
                    rgb_blend_operation: 0,
                    source_alpha_blend_factor: 1,
                    destination_alpha_blend_factor: 0,
                    alpha_blend_operation: 0,
                    write_mask: 0xf,
                })],
                depth_attachment_format: Some(252),
                stencil_attachment_format: Some(252),
                sample_count: 1,
                alpha_to_coverage_enabled: true,
                rasterization_enabled: true,
                input_primitive_topology: 3,
                support_indirect_command_buffers: false,
                color_attachment_mapping_state: 0,
                tessellation: None,
            }),
        },
        md::Record::DepthStencilState {
            id: id(6),
            desc: md::DepthStencilDesc {
                depth_compare_function: 3,
                depth_write_enabled: true,
                front: stencil,
                back: stencil,
            },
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
                    render_target_width: 64,
                    render_target_height: 32,
                    render_target_array_length: 1,
                    default_raster_sample_count: 1,
                    visibility_result_buffer: None,
                    encoder_options: 0,
                    support_color_attachment_mapping: false,
                }),
                md::Command::SetRenderPipelineState(Some(id(5))),
                md::Command::SetViewport(md::Viewport {
                    origin_x: 0.0,
                    origin_y: 0.0,
                    width: 32.0,
                    height: 16.0,
                    znear: 0.0,
                    zfar: 1.0,
                }),
                md::Command::SetScissorRect(md::ScissorRect {
                    x: 1,
                    y: 2,
                    width: 30,
                    height: 16,
                }),
                md::Command::SetCullMode(2),
                md::Command::SetFrontFacingWinding(1),
                md::Command::SetTriangleFillMode(1),
                md::Command::SetDepthBias {
                    depth_bias: 0.25,
                    slope_scale: 0.5,
                    clamp: 0.1,
                },
                md::Command::SetDepthClipMode(1),
                md::Command::SetStencilReferenceValue(9),
                md::Command::SetDepthStencilState(Some(id(6))),
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 3,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::SetViewport(md::Viewport {
                    origin_x: 0.0,
                    origin_y: 0.0,
                    width: 64.0,
                    height: 32.0,
                    znear: 0.0,
                    zfar: 1.0,
                }),
                md::Command::SetCullMode(1),
                md::Command::SetFrontFacingWinding(0),
                md::Command::SetTriangleFillMode(0),
                md::Command::SetDepthBias {
                    depth_bias: 0.5,
                    slope_scale: 1.0,
                    clamp: 0.2,
                },
                md::Command::SetDepthClipMode(0),
                md::Command::SetStencilReferenceValue(3),
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 3,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
    ];
    metal_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let draw = run_command(format!("draw {quoted_capture} 12 --json"));
    assert_eq!(draw.code, 0, "{}", draw.text);
    let parsed: serde_json::Value = serde_json::from_str(&draw.text).unwrap();
    assert_eq!(parsed["stencil_ref"], 9);
    assert_eq!(parsed["viewport_rects"][0]["x"], 0.0);
    assert_eq!(parsed["viewport_rects"][0]["width"], 32.0);
    assert_eq!(parsed["viewport_rects"][0]["height"], 16.0);
    assert_eq!(parsed["scissor_rects"][0]["left"], 1);
    assert_eq!(parsed["scissor_rects"][0]["top"], 2);
    assert_eq!(parsed["scissor_rects"][0]["right"], 31);
    assert_eq!(parsed["scissor_rects"][0]["bottom"], 18);
    assert_eq!(parsed["rasterizer"]["fill"], "WIREFRAME");
    assert_eq!(parsed["rasterizer"]["cull"], "BACK");
    assert_eq!(parsed["rasterizer"]["front_ccw"], true);
    assert_eq!(parsed["rasterizer"]["depth_bias"], 0.25);
    assert!((parsed["rasterizer"]["depth_bias_clamp"].as_f64().unwrap() - 0.1).abs() < 1e-6);
    assert_eq!(parsed["rasterizer"]["slope_scaled_depth_bias"], 0.5);
    assert_eq!(parsed["rasterizer"]["depth_clip"], false);
    assert_eq!(parsed["blend"]["alpha_to_coverage"], true);
    assert_eq!(parsed["blend"]["targets"][0]["enabled"], true);
    assert_eq!(parsed["blend"]["targets"][0]["src_color"], "SRC_ALPHA");
    assert_eq!(
        parsed["blend"]["targets"][0]["dst_color"],
        "ONE_MINUS_SRC_ALPHA"
    );
    assert_eq!(parsed["blend"]["targets"][0]["color_op"], "ADD");
    assert_eq!(parsed["blend"]["targets"][0]["src_alpha"], "ONE");
    assert_eq!(parsed["blend"]["targets"][0]["dst_alpha"], "ZERO");
    assert_eq!(parsed["blend"]["targets"][0]["alpha_op"], "ADD");
    assert_eq!(parsed["blend"]["targets"][0]["write_mask"], 15);
    assert_eq!(parsed["depth_stencil"]["depth_test"], true);
    assert_eq!(parsed["depth_stencil"]["depth_write"], true);
    assert_eq!(parsed["depth_stencil"]["depth_compare"], "LESS_OR_EQUAL");
    assert_eq!(parsed["depth_stencil"]["stencil_test"], true);
    assert_eq!(parsed["depth_stencil"]["stencil_read_mask"], 255);
    assert_eq!(parsed["depth_stencil"]["stencil_write_mask"], 255);
    assert_eq!(parsed["depth_stencil"]["front"]["compare"], "EQUAL");
    assert_eq!(parsed["depth_stencil"]["front"]["pass"], "REPLACE");

    let diff = run_command(format!("state-diff {quoted_capture} 12 20 --json"));
    assert_eq!(diff.code, 0, "{}", diff.text);
    let parsed: serde_json::Value = serde_json::from_str(&diff.text).unwrap();
    assert_eq!(parsed["identical"], false);
    assert_eq!(parsed["counts"]["binding"], 0);
    assert_eq!(parsed["counts"]["attachment"], 0);
    let fields: Vec<&str> = parsed["differences"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|difference| difference["category"] == "state")
        .map(|difference| difference["field"].as_str().unwrap())
        .collect();
    for field in [
        "stencil_ref",
        "viewport_rects[0].width",
        "rasterizer.fill",
        "rasterizer.cull",
        "rasterizer.front_ccw",
        "rasterizer.depth_bias",
        "rasterizer.depth_bias_clamp",
        "rasterizer.slope_scaled_depth_bias",
        "rasterizer.depth_clip",
    ] {
        assert!(fields.contains(&field), "missing {field} in {fields:?}");
    }
}

#[test]
fn metal_diff_maps_packed_formats_and_diagnoses_unsliceable_textures() {
    let dir = TempDir::new("diff-formats");
    let write = |path: &Path, pixel_format: u32, data: Vec<u8>| {
        let records = vec![
            md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
            md::Record::Device(md::DeviceInfo {
                name: "Apple GPU".to_owned(),
                registry_id: 3,
            }),
            md::Record::Resource {
                id: ObjectId::from_raw(1),
                created: 1,
                resource: md::ResourceDesc {
                    name: "texture".to_owned(),
                    kind: md::ResourceKind::Texture(md::TextureDesc {
                        texture_type: layout::TEXTURE_TYPE_2D,
                        pixel_format,
                        width: 2,
                        height: 1,
                        depth: 1,
                        mipmap_level_count: 1,
                        sample_count: 1,
                        array_length: 1,
                        usage: 5,
                        options: 0,
                    }),
                },
            },
            md::Record::FrameBegin(1),
            md::Record::Commands {
                frame: 1,
                commands: Vec::new(),
            },
            md::Record::FrameEnd(1),
            md::Record::Content {
                frame: 1,
                stage: ContentStage::End,
                resource: ObjectId::from_raw(1),
                data,
            },
        ];
        metal_file::write(path, &records).unwrap();
    };
    for code in [41, 42, 43] {
        let left = dir.path().join(format!("left-{code}.lcap"));
        let right = dir.path().join(format!("right-{code}.lcap"));
        write(&left, code, vec![10, 20, 30, 40]);
        write(&right, code, vec![11, 20, 30, 40]);
        let json = run_command(format!(
            "diff {} {} --content --json",
            quoted(&left),
            quoted(&right)
        ));
        assert_eq!(json.code, 0, "{}", json.text);
        let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
        assert_eq!(parsed["content_count"], 1, "{}", json.text);
        let divergence = &parsed["content_divergences"][0];
        assert_eq!(divergence["slot"], "color mip=0 layer=0 sample=0");
        assert_eq!(divergence["image"]["extent"], serde_json::json!([2, 1, 1]));
        assert!(divergence["image_error"].is_null(), "{}", json.text);
    }
    let write_tensor = |path: &Path, data: Vec<u8>| {
        let records = vec![
            md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
            md::Record::Device(md::DeviceInfo {
                name: "Apple GPU".to_owned(),
                registry_id: 3,
            }),
            md::Record::Resource {
                id: ObjectId::from_raw(1),
                created: 1,
                resource: md::ResourceDesc {
                    name: "tensor".to_owned(),
                    kind: md::ResourceKind::Tensor(md::TensorDesc {
                        dimensions: vec![2],
                        strides: None,
                        data_type: md::TENSOR_DATA_TYPE_FLOAT32,
                        usage: md::TENSOR_USAGE_COMPUTE,
                        resource_options: 0,
                        buffer: None,
                    }),
                },
            },
            md::Record::FrameBegin(1),
            md::Record::Commands {
                frame: 1,
                commands: Vec::new(),
            },
            md::Record::FrameEnd(1),
            md::Record::Content {
                frame: 1,
                stage: ContentStage::End,
                resource: ObjectId::from_raw(1),
                data,
            },
        ];
        metal_file::write(path, &records).unwrap();
    };
    let left = dir.path().join("left-tensor.lcap");
    let right = dir.path().join("right-tensor.lcap");
    write_tensor(&left, vec![1, 2, 3, 4, 5, 6, 7, 8]);
    write_tensor(&right, vec![1, 2, 3, 4, 5, 6, 7, 9]);
    let json = run_command(format!(
        "diff {} {} --content --json",
        quoted(&left),
        quoted(&right)
    ));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    let divergence = &parsed["content_divergences"][0];
    assert_eq!(divergence["slot"], "resource", "{}", json.text);
    assert!(
        divergence["image_error"]
            .as_str()
            .unwrap()
            .contains("content slicing failed: Metal tensor content has no image subresources"),
        "{}",
        json.text
    );
}
