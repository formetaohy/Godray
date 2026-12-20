use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, run_session};
use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::file as direct3d_file;
use lampas_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};
use lampas_model::direct3d as md;
use lampas_model::{ContentStage, Record as VulkanRecord};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-direct3d-{name}-{}-{sequence}",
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

fn assert_success(reply: &Reply, expected: &str) {
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(
        reply.text.contains(expected),
        "missing {expected:?} in {}",
        reply.text
    );
}

fn assert_failure(reply: &Reply, expected: &str) {
    assert_eq!(reply.code, 1, "{}", reply.text);
    assert!(
        reply.text.contains(expected),
        "missing {expected:?} in {}",
        reply.text
    );
}

fn write_direct3d_capture(path: &Path, blocker: Option<&str>) {
    write_direct3d_capture_filled(path, blocker, 7);
}

fn write_direct3d_capture_filled(path: &Path, blocker: Option<&str>, fill: u8) {
    let upload = ObjectId::from_raw(1);
    let output = ObjectId::from_raw(2);
    let mut records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md::Record::Resource {
            id: upload,
            created: 1,
            resource: md::ResourceDesc {
                name: "upload".to_owned(),
                heap: md::HeapType::Upload,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size: 64 },
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::Resource {
            id: output,
            created: 1,
            resource: md::ResourceDesc {
                name: "output".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size: 64 },
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::Queue {
            id: ObjectId::from_raw(10),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: ObjectId::from_raw(10),
                commands: vec![
                    md::Command::Barrier(md::ResourceBarrier::Transition {
                        resource: output,
                        subresource: 0,
                        before: 0,
                        after: 8,
                        flags: 0,
                    }),
                    md::Command::CopyBufferRegion {
                        destination: output,
                        destination_offset: 0,
                        source: upload,
                        source_offset: 0,
                        size: 64,
                    },
                ],
            },
        },
        md::Record::EventStacks {
            frame: 1,
            first: 1,
            stacks: vec![1, 2],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: upload,
            data: vec![fill; 64],
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: output,
            data: vec![fill; 64],
        },
        md::Record::Warning("note".to_owned()),
        md::Record::CallStack {
            id: 1,
            stack: lampas_core::CallStack {
                frames: vec![lampas_core::StackFrame {
                    module: "probe.exe".to_owned(),
                    offset: 0x1100,
                }],
            },
        },
        md::Record::CallStack {
            id: 2,
            stack: lampas_core::CallStack {
                frames: vec![
                    lampas_core::StackFrame {
                        module: "probe.exe".to_owned(),
                        offset: 0x2200,
                    },
                    lampas_core::StackFrame {
                        module: "renderer.dll".to_owned(),
                        offset: 0x3300,
                    },
                ],
            },
        },
        md::Record::ResourceStack {
            resource: output,
            stack: 1,
        },
    ];
    records.push(md::Record::Fault(md::D3dFaultReport {
        frame: Some(1),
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
            recent_freed_allocations: Vec::new(),
        }),
        debug_messages: Vec::new(),
        call_stack: lampas_core::CallStack {
            frames: vec![lampas_core::StackFrame {
                module: "probe.exe".to_owned(),
                offset: 0x7700,
            }],
        },
    }));
    if let Some(reason) = blocker {
        records.push(md::Record::Blocker(reason.to_owned()));
    }
    direct3d_file::write(path, &records).unwrap();
}

fn write_d3d12_state_diff_capture(path: &Path, base: u32, viewport_width: f32) {
    let buffer = ObjectId::from_raw(base + 1);
    let root = ObjectId::from_raw(base + 8);
    let pipeline = ObjectId::from_raw(base + 10);
    let heap = ObjectId::from_raw(base + 30);
    let queue = ObjectId::from_raw(base + 40);
    let mut root_blob = Vec::new();
    for word in [2u32, 1, 24, 0, 0, 0, 0, 5, 36, 1, 44, 2, 1, 0, 0, 0, 0] {
        root_blob.extend_from_slice(&word.to_le_bytes());
    }
    let blend_target = md::RenderTargetBlend {
        blend_enable: true,
        logic_op_enable: false,
        src_blend: 5,
        dest_blend: 6,
        blend_op: 1,
        src_blend_alpha: 5,
        dest_blend_alpha: 6,
        blend_op_alpha: 1,
        logic_op: 0,
        render_target_write_mask: 0xf,
    };
    let stencil_op = md::DepthStencilOp {
        stencil_fail_op: 2,
        stencil_depth_fail_op: 3,
        stencil_pass_op: 4,
        stencil_func: 7,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: buffer,
            created: 1,
            resource: md::ResourceDesc {
                name: "cbuffer".to_owned(),
                heap: md::HeapType::Upload,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size: 256 },
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::RootSignature {
            id: root,
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: root_blob,
                library: None,
            },
        },
        md::Record::Pipeline {
            id: pipeline,
            pipeline: md::PipelineDesc::Graphics(Box::new(md::GraphicsPipeline {
                root_signature: Some(root),
                vs: Vec::new(),
                ps: Vec::new(),
                ds: Vec::new(),
                hs: Vec::new(),
                gs: Vec::new(),
                stream_output: md::StreamOutput {
                    entries: Vec::new(),
                    buffer_strides: Vec::new(),
                    rasterized_stream: 0,
                },
                blend_state: md::BlendDesc {
                    alpha_to_coverage_enable: true,
                    independent_blend_enable: false,
                    render_targets: [blend_target; 8],
                },
                sample_mask: 0xf0f0f0f0,
                rasterizer_state: md::RasterizerDesc {
                    fill_mode: 2,
                    cull_mode: 3,
                    front_counter_clockwise: true,
                    depth_bias: 7,
                    depth_bias_clamp: 0.5,
                    slope_scaled_depth_bias: 0.25,
                    depth_clip_enable: false,
                    multisample_enable: true,
                    antialiased_line_enable: true,
                    forced_sample_count: 2,
                    conservative_raster: 1,
                },
                depth_stencil_state: md::DepthStencilDesc {
                    depth_enable: true,
                    depth_write_mask: 0,
                    depth_func: 4,
                    stencil_enable: true,
                    stencil_read_mask: 0x3f,
                    stencil_write_mask: 0x0f,
                    front_face: stencil_op,
                    back_face: stencil_op,
                },
                input_layout: Vec::new(),
                ib_strip_cut_value: 0,
                primitive_topology_type: 4,
                num_render_targets: 0,
                rtv_formats: [0; 8],
                dsv_format: 0,
                sample_count: 1,
                sample_quality: 0,
                node_mask: 0,
                cached_pso: Vec::new(),
                flags: 0,
            })),
        },
        md::Record::DescriptorHeap {
            id: heap,
            heap: md::DescriptorHeapDesc {
                heap_type: 1,
                num_descriptors: 1,
                flags: 0,
                node_mask: 0,
                gpu_start: 0,
                increment: 0,
            },
        },
        md::Record::Descriptor {
            frame: 1,
            heap,
            index: 0,
            descriptor: md::Descriptor::ConstantBufferView {
                buffer: Some(buffer),
                offset: 64,
                size: 128,
            },
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::SetDescriptorHeaps { heaps: vec![heap] },
                    md::Command::SetPipelineState {
                        pipeline: Some(pipeline),
                    },
                    md::Command::SetGraphicsRootSignature {
                        root_signature: Some(root),
                    },
                    md::Command::SetGraphicsRootDescriptorTable {
                        root_parameter: 0,
                        base: md::DescriptorRef { heap, index: 0 },
                    },
                    md::Command::RSSetViewports {
                        viewports: vec![md::Viewport {
                            top_left_x: 0.0,
                            top_left_y: 0.0,
                            width: viewport_width,
                            height: 4.0,
                            min_depth: 0.0,
                            max_depth: 1.0,
                        }],
                    },
                    md::Command::RSSetScissorRects {
                        rects: vec![md::Rect {
                            left: 0,
                            top: 0,
                            right: 100,
                            bottom: 50,
                        }],
                    },
                    md::Command::OMSetBlendFactor {
                        factor: [0.5, 0.25, 0.125, 1.0],
                    },
                    md::Command::OMSetStencilRef { value: 9 },
                    md::Command::DrawInstanced {
                        vertex_count_per_instance: 3,
                        instance_count: 1,
                        start_vertex_location: 0,
                        start_instance_location: 0,
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
    ];
    direct3d_file::write(path, &records).unwrap();
}

#[test]
fn direct3d_state_diff_normalizes_independent_capture_identity() {
    let dir = TempDir::new("state-diff-identity");
    let left = dir.path().join("left.lcap");
    let right = dir.path().join("right.lcap");
    let different = dir.path().join("different.lcap");
    write_d3d12_state_diff_capture(&left, 0, 4.0);
    write_d3d12_state_diff_capture(&right, 100, 4.0);
    write_d3d12_state_diff_capture(&different, 0, 8.0);
    let left_path = quoted(&left);
    let right_path = quoted(&right);
    let different_path = quoted(&different);

    let identical = run_command(format!(
        "state-diff {left_path} 9 9 --right-capture {right_path} --json"
    ));
    assert_eq!(identical.code, 0, "{}", identical.text);
    let parsed: serde_json::Value = serde_json::from_str(&identical.text).unwrap();
    assert_eq!(parsed["identical"], true, "{}", identical.text);

    let changed = run_command(format!(
        "state-diff {left_path} 9 9 --right-capture {different_path}"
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
            .contains("difference category=state field=viewport_rects[0].width left=4 right=8"),
        "{}",
        changed.text
    );
}

fn write_vulkan_capture(path: &Path) {
    let target = SpoolTarget::beside(path);
    let mut objects = ChunkSpool::new(&target);
    let environment =
        lampas_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    let contents = ChunkSpool::new(&target);
    let recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    frames
        .push(
            ids::FRAME_BEGIN,
            Category::Metadata,
            &VulkanRecord::FrameBegin(1).encode().unwrap(),
        )
        .unwrap();
    frames
        .push(
            ids::FRAME_END,
            Category::Metadata,
            &VulkanRecord::FrameEnd(1).encode().unwrap(),
        )
        .unwrap();
    lampas_format::write(
        path,
        GraphicsApi::Vulkan,
        &[
            Section {
                kind: SectionKind::Objects,
                spool: &objects,
            },
            Section {
                kind: SectionKind::Contents,
                spool: &contents,
            },
            Section {
                kind: SectionKind::Recordings,
                spool: &recordings,
            },
            Section {
                kind: SectionKind::Frames,
                spool: &frames,
            },
        ],
    )
    .unwrap();
}

#[test]
fn direct3d_capture_reports_summary_resources_events_and_validation() {
    let dir = TempDir::new("inspect");
    let capture = dir.path().join("capture.lcap");
    write_direct3d_capture(&capture, None);
    let quoted_capture = quoted(&capture);
    let lines = vec![
        format!("summary {quoted_capture}"),
        format!("summary {quoted_capture} --frame 1"),
        format!("summary {quoted_capture} --frame 9"),
        format!("resources {quoted_capture}"),
        format!("resources {quoted_capture} --kind buffer"),
        format!("resources {quoted_capture} --kind image"),
        format!("resources {quoted_capture} --event 1"),
        format!("resources {quoted_capture} --event 2"),
        format!("events {quoted_capture}"),
        format!("events {quoted_capture} --draws"),
        format!("events {quoted_capture} --limit 1"),
        format!("validate {quoted_capture}"),
    ];
    let replies = run_lines(&lines);
    assert_eq!(replies.len(), lines.len());
    for expected in [
        "graphics Direct3D 12",
        "executable probe.exe",
        "featureLevel 0xc000",
        "device adapter",
        "resources 2",
        "frame 1 commands 2",
        "contentBytes 128",
        "warning note",
    ] {
        assert_success(&replies[0], expected);
    }
    assert_success(&replies[1], "frame 1 commands 2");
    assert_failure(&replies[2], "direct3d capture frame 9 is missing");
    assert_success(
        &replies[3],
        "resource 1 kind buffer size 64B heap upload state 0x0 name upload",
    );
    assert_success(
        &replies[3],
        "resource 2 kind buffer size 64B heap default state 0x0",
    );
    assert_success(&replies[3], "resources 2");
    assert_success(&replies[4], "resources 2");
    assert_success(&replies[5], "resources 0");
    assert!(
        !replies[5].text.contains("resource 1"),
        "{}",
        replies[5].text
    );
    assert_success(&replies[6], "resource 2");
    assert!(
        !replies[6].text.contains("resource 1"),
        "{}",
        replies[6].text
    );
    assert_success(&replies[6], "resources 1");
    assert_success(&replies[7], "resource 1");
    assert_success(&replies[7], "resource 2");
    assert_success(&replies[7], "resources 2");
    assert_success(&replies[8], "event 1 barrier #2 0x0 -> 0x8");
    assert_success(&replies[8], "event 2 copy #1@0 -> #2@0 bytes 64");
    assert_success(&replies[8], "events 2");
    assert_success(&replies[9], "events 0");
    assert!(!replies[9].text.contains("event 1"), "{}", replies[9].text);
    assert_success(&replies[10], "event 1 barrier #2 0x0 -> 0x8");
    assert!(
        !replies[10].text.contains("event 2"),
        "{}",
        replies[10].text
    );
    assert_success(&replies[11], "api Direct3D 12");
    assert_success(&replies[11], "resources 2");
    assert_success(&replies[11], "frames 1");
    assert_success(&replies[11], "warnings 1");
    assert_success(&replies[11], "warning note");
    assert_success(&replies[11], "chunks ");
    assert_success(&replies[11], "raw ");
    assert_success(&replies[11], "stored ");
}

#[test]
fn direct3d_content_exports_buffers_and_rejects_invalid_selection() {
    let dir = TempDir::new("content");
    let capture = dir.path().join("capture.lcap");
    write_direct3d_capture(&capture, None);
    let quoted_capture = quoted(&capture);
    let out = dir.path().join("content.raw");
    let directory = dir.path().join("all");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --stage start --out {}",
        quoted(&out)
    ));
    assert_success(&reply, "64B buffer");
    assert_eq!(std::fs::read(&out).unwrap(), vec![7; 64]);
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --stage start --out {}",
        quoted(&out)
    ));
    assert_failure(&reply, "exists:");
    std::fs::write(&out, b"old").unwrap();
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --stage start --out {} --force",
        quoted(&out)
    ));
    assert_success(&reply, "64B buffer");
    assert_eq!(std::fs::read(&out).unwrap(), vec![7; 64]);
    let reply = run_command(format!(
        "content {quoted_capture} --resource 2 --dir {}",
        quoted(&directory)
    ));
    assert_success(&reply, "files=1 size=64B");
    assert_eq!(
        std::fs::read(directory.join("2-buffer.raw")).unwrap(),
        vec![7; 64]
    );
    let missing_out = dir.path().join("missing.raw");
    let reply = run_command(format!("content {quoted_capture} --resource 2"));
    assert_failure(&reply, "content needs --out or --dir");
    let reply = run_command(format!(
        "content {quoted_capture} --out {}",
        quoted(&missing_out)
    ));
    assert_failure(&reply, "has no presented image");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --stage end --out {}",
        quoted(&missing_out)
    ));
    assert_failure(&reply, "resource 1 has no end content");
    let rejections = [
        format!(
            "content {quoted_capture} --resource 1 --mip 1 --out {}",
            quoted(&missing_out)
        ),
        format!(
            "content {quoted_capture} --resource 1 --layer 1 --out {}",
            quoted(&missing_out)
        ),
        format!(
            "content {quoted_capture} --resource 1 --sample 1 --out {}",
            quoted(&missing_out)
        ),
        format!(
            "content {quoted_capture} --resource 1 --slice 0 --dir {}",
            quoted(&directory)
        ),
        format!(
            "content {quoted_capture} --resource 1 --aspect color --out {}",
            quoted(&missing_out)
        ),
    ];
    for line in rejections {
        let reply = run_command(line);
        assert_failure(&reply, "is a buffer and has no subresources");
    }
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --frame 9 --out {}",
        quoted(&missing_out)
    ));
    assert_failure(&reply, "direct3d capture frame 9 is missing");
    let reply = run_command(format!("stats {quoted_capture} --resource 1 --stage start"));
    assert_success(&reply, "resource 1 buffer upload stage=start bytes=64B");
    assert_success(&reply, "min=7 max=7 mean=7 nonzero=64 distinct=1");
    let reply = run_command(format!(
        "stats {quoted_capture} --resource 1 --stage start --mip 1"
    ));
    assert_failure(&reply, "is a buffer and has no subresources");
}

#[test]
fn direct3d_replay_validates_boundary_options_and_delegates_to_replay() {
    let dir = TempDir::new("replay");
    let capture = dir.path().join("capture.lcap");
    write_direct3d_capture(&capture, None);
    let blocked = dir.path().join("blocked.lcap");
    write_direct3d_capture(&blocked, Some("gpu unsupported"));
    let quoted_capture = quoted(&capture);
    let out = dir.path().join("replay.png");
    let missing_event = run_command(format!("replay {quoted_capture} --event 9"));
    assert_failure(&missing_event, "has no event 9");
    let missing_image = run_command(format!("replay {quoted_capture} --image 99"));
    assert_failure(&missing_image, "has no resource 99");
    let no_presented = run_command(format!("replay {quoted_capture} --out {}", quoted(&out)));
    assert_failure(&no_presented, "has no presented image");
    let edit = dir.path().join("edit.raw");
    std::fs::write(&edit, vec![4u8; 64]).unwrap();
    let boundary_edit = run_command(format!(
        "replay {quoted_capture} --event 1 --edit 1:1={}",
        quoted(&edit)
    ));
    assert_failure(
        &boundary_edit,
        "content edits by event cannot be combined with a replay boundary",
    );
    let reply = run_command(format!("replay {quoted_capture} --frame 9 --no-compare"));
    assert_failure(&reply, "direct3d capture frame 9 is missing");
    let bad = dir.path().join("bad.raw");
    std::fs::write(&bad, vec![0u8; 63]).unwrap();
    let reply = run_command(format!(
        "replay {quoted_capture} --content 1={}",
        quoted(&bad)
    ));
    assert_failure(&reply, "expected 64");
    let shader = dir.path().join("shader.dxil");
    let mut bytes = vec![0u8; 32];
    bytes[..4].copy_from_slice(b"DXBC");
    std::fs::write(&shader, bytes).unwrap();
    let reply = run_command(format!(
        "replay {quoted_capture} --shader 1={}",
        quoted(&shader)
    ));
    assert_failure(
        &reply,
        "must be pipeline:ID:STAGE or state:ID:library:INDEX",
    );
    let reply = run_command(format!(
        "replay {quoted_capture} --shader pipeline:99:cs={}",
        quoted(&shader)
    ));
    assert_failure(&reply, "Direct3D 12 pipeline 99 is missing");
    let short_edit = dir.path().join("short-edit.raw");
    std::fs::write(&short_edit, vec![4u8; 63]).unwrap();
    let reply = run_command(format!(
        "replay {quoted_capture} --edit 1:1={}",
        quoted(&short_edit)
    ));
    assert_failure(&reply, "expected 64");
    let reply = run_command(format!(
        "replay {quoted_capture} --edit 9:2={}",
        quoted(&edit)
    ));
    assert_failure(&reply, "event 9 does not exist in frame 1");
    let reply = run_command(format!("replay {} --frame 1", quoted(&blocked)));
    assert_eq!(reply.code, 1, "{}", reply.text);
    if cfg!(windows) {
        assert!(
            reply
                .text
                .contains("direct3d capture carries blocker: gpu unsupported"),
            "{}",
            reply.text
        );
    } else {
        assert!(
            reply
                .text
                .contains("Direct3D 12 replay is only available on Windows"),
            "{}",
            reply.text
        );
    }
}

#[test]
fn direct3d_unsupported_commands_leave_other_apis_unaffected() {
    let dir = TempDir::new("dispatch");
    let capture = dir.path().join("capture.lcap");
    write_direct3d_capture(&capture, None);
    let vulkan = dir.path().join("vulkan.lcap");
    write_vulkan_capture(&vulkan);
    let quoted_capture = quoted(&capture);
    let out = dir.path().join("out.bin");
    let small = dir.path().join("small.lcap");
    let oracle = if cfg!(windows) {
        "cmd /C exit 0"
    } else {
        "sh -c \"exit 0\""
    };
    let reply = run_command(format!(
        "minimize {quoted_capture} --out {} --oracle {oracle}",
        quoted(&small)
    ));
    assert_success(&reply, &format!("minimized {}", small.display()));
    assert_success(&reply, "recordings 1/1");
    assert_success(&reply, "commands 1/1");
    let same = run_command(format!("diff {quoted_capture} {quoted_capture}"));
    assert_success(&same, "identical 1");
    let other = dir.path().join("other.lcap");
    write_direct3d_capture_filled(&other, None, 9);
    let different = run_command(format!(
        "diff {quoted_capture} {} --content",
        quoted(&other)
    ));
    assert_success(&different, "identical 0");
    assert_success(&different, "contentDivergences 2");
    assert_success(&different, "firstByte=0 left=0x07 right=0x09");
    let cross = run_command(format!("diff {quoted_capture} {}", quoted(&vulkan)));
    assert_failure(
        &cross,
        "cannot diff captures from different APIs: left Direct3D 12, right Vulkan",
    );
    let draw = run_command(format!("draw {quoted_capture} 1"));
    assert_success(&draw, "frame 1 event 1");
    assert_success(&draw, "pipeline none");
    assert_success(&draw, "event-resources 2");
    let draw_missing = run_command(format!("draw {quoted_capture} 9"));
    assert_failure(&draw_missing, "has no event 9");
    let usage = run_command(format!("usage {quoted_capture} 1"));
    assert_success(&usage, "resource 1 buffer upload");
    assert_success(&usage, "2 read copy #1@0 -> #2@0 bytes 64");
    let usage_missing = run_command(format!("usage {quoted_capture} 9"));
    assert_failure(&usage_missing, "has no resource 9");
    let shaders = run_command(format!("shaders {quoted_capture}"));
    assert_success(&shaders, "shaders 0");
    let history = run_command(format!("history {quoted_capture} 0 0"));
    assert_failure(&history, "has no presented image");
    let history_buffer = run_command(format!("history {quoted_capture} 0 0 --resource 1"));
    assert_failure(&history_buffer, "is a buffer and has no pixels");
    let profile = run_command(format!("profile {quoted_capture} --frame 9"));
    assert_failure(&profile, "direct3d capture frame 9 is missing");
    let messages = run_command(format!("messages {quoted_capture} 1"));
    assert_eq!(messages.code, 1, "{}", messages.text);
    if cfg!(windows) {
        assert!(
            messages.text.contains(
                "Direct3D 12 shader messages requires a draw or dispatch event, but event 1 is not"
            ),
            "{}",
            messages.text
        );
    } else {
        assert!(
            messages
                .text
                .contains("Direct3D 12 shader messages are only available on Windows"),
            "{}",
            messages.text
        );
    }
    let calls = run_command(format!("events {quoted_capture} --calls"));
    assert_success(&calls, "seq queue depth call");
    assert_success(&calls, "1 q10 0 barrier #2 0x0 -> 0x8");
    assert_success(&calls, "1 q10 0 copy #1@0 -> #2@0 bytes 64");
    assert_success(
        &run_command(format!("submissions {quoted_capture}")),
        "1 execute 10 commands 2",
    );
    assert_success(&run_command(format!("timing {quoted_capture}")), "timing 0");
    assert_success(
        &run_command(format!("pipelines {quoted_capture}")),
        "pipelines 0",
    );
    let reply = run_command(format!("content {quoted_capture} --out {}", quoted(&out)));
    assert_failure(&reply, "has no presented image");
    let quoted_vulkan = quoted(&vulkan);
    for (line, expected) in [
        (format!("summary {quoted_vulkan}"), "api Vulkan"),
        (format!("resources {quoted_vulkan}"), "resources 0"),
        (format!("events {quoted_vulkan}"), "events 0"),
        (format!("events {quoted_vulkan} --calls"), "calls 0"),
        (format!("validate {quoted_vulkan}"), "api Vulkan"),
    ] {
        let reply = run_command(line);
        assert_success(&reply, expected);
        assert!(!reply.text.contains("Direct3D"), "{}", reply.text);
    }
    let reply = run_command(format!(
        "content {quoted_vulkan} --resource 1 --out {}",
        quoted(&out)
    ));
    assert_failure(&reply, "has no resource 1");
    assert!(!reply.text.contains("Direct3D"), "{}", reply.text);
}

#[test]
fn direct3d_capture_reports_extended_commands_and_queries() {
    let dir = TempDir::new("extended");
    let capture = dir.path().join("extended.lcap");
    let upload = ObjectId::from_raw(1);
    let output = ObjectId::from_raw(2);
    let root = ObjectId::from_raw(8);
    let signature = ObjectId::from_raw(9);
    let query_heap = ObjectId::from_raw(10);
    let fence = ObjectId::from_raw(11);
    let queue = ObjectId::from_raw(12);
    let swapchain = ObjectId::from_raw(13);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: upload,
            created: 1,
            resource: md::ResourceDesc {
                name: "upload".to_owned(),
                heap: md::HeapType::Upload,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size: 1024 },
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::Resource {
            id: output,
            created: 1,
            resource: md::ResourceDesc {
                name: "output".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size: 1024 },
                placement: md::ResourcePlacement::Reserved,
            },
        },
        md::Record::RootSignature {
            id: root,
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: vec![1, 2, 3],
                library: None,
            },
        },
        md::Record::CommandSignature {
            id: signature,
            signature: md::CommandSignature {
                root_signature: Some(root),
                byte_stride: 12,
                node_mask: 0,
                arguments: vec![md::IndirectArgument::Dispatch],
            },
        },
        md::Record::QueryHeap {
            id: query_heap,
            heap: md::QueryHeapDesc {
                query_type: 1,
                count: 2,
                node_mask: 0,
                flags: 0,
            },
        },
        md::Record::Fence {
            id: fence,
            fence: md::FenceDesc {
                initial_value: 0,
                flags: 0,
            },
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::Swapchain {
            id: swapchain,
            swapchain: md::SwapchainDesc {
                width: 64,
                height: 64,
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
        },
        md::Record::FrameBegin(1),
        md::Record::FenceValue {
            frame: 1,
            fence,
            value: 2,
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::ResolveSubresource {
                        destination: output,
                        destination_subresource: 0,
                        source: upload,
                        source_subresource: 0,
                        format: 28,
                    },
                    md::Command::ExecuteIndirect {
                        command_signature: signature,
                        max_command_count: 2,
                        argument_buffer: upload,
                        argument_buffer_offset: 16,
                        count_buffer: Some(upload),
                        count_buffer_offset: 32,
                    },
                    md::Command::SOSetTargets {
                        start_slot: 0,
                        targets: vec![md::StreamOutputTarget {
                            buffer: upload,
                            offset: 0,
                            size: 64,
                            filled_size_buffer: upload,
                            filled_size_offset: 64,
                        }],
                    },
                    md::Command::BeginQuery {
                        heap: query_heap,
                        query_type: 2,
                        index: 0,
                    },
                    md::Command::EndQuery {
                        heap: query_heap,
                        query_type: 2,
                        index: 0,
                    },
                    md::Command::ResolveQueryData {
                        heap: query_heap,
                        query_type: 2,
                        start_index: 0,
                        query_count: 1,
                        destination: upload,
                        destination_offset: 0,
                    },
                    md::Command::SetPredication {
                        buffer: Some(upload),
                        offset: 0,
                        operation: 0,
                    },
                    md::Command::Marker(md::Marker {
                        kind: md::MarkerKind::Set,
                        metadata: 1,
                        data: vec![65],
                    }),
                    md::Command::CopyTiles {
                        resource: output,
                        start: md::TileCoordinate {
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
                        buffer: upload,
                        buffer_offset: 0,
                        flags: 0,
                    },
                    md::Command::ClearState { pipeline: None },
                ],
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Signal {
                queue,
                fence,
                value: 3,
            },
        },
        md::Record::Present {
            frame: 1,
            present: md::Present {
                swapchain,
                image_index: 0,
                image: output,
                sync_interval: 1,
                flags: 0,
            },
        },
        md::Record::FrameEnd(1),
        md::Record::QueryResult {
            frame: 1,
            result: md::QueryResult {
                heap: query_heap,
                query_type: 2,
                index: 0,
                event: 5,
                counters: 1,
                values: vec![1],
            },
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!("events {quoted_capture}"));
    assert_success(
        &reply,
        "event 1 resolve-subresource #1:0 -> #2:0 format 0x1c",
    );
    assert_success(
        &reply,
        "event 2 execute-indirect signature #9 max 2 args #1@16 count #1@32",
    );
    assert_success(&reply, "event 3 so-targets slot 0 count 1");
    assert_success(&reply, "event 4 begin-query heap #10 type 2 index 0");
    assert_success(&reply, "event 5 end-query heap #10 type 2 index 0");
    assert_success(
        &reply,
        "event 6 resolve-query heap #10 type 2 start 0 count 1 -> #1@0",
    );
    assert_success(&reply, "event 7 predication #1@0 op 0");
    assert_success(&reply, "event 8 marker \"A\"");
    assert_success(&reply, "event 9 copy-tiles #2 -> #1@0");
    assert_success(&reply, "event 10 clear-state pipeline none");
    assert_success(&reply, "events 10");
    let reply = run_command(format!("validate {quoted_capture}"));
    assert_success(&reply, "queues 1");
    assert_success(&reply, "fences 1");
    assert_success(&reply, "queryHeaps 1");
    assert_success(&reply, "commandSignatures 1");
    assert_success(&reply, "swapchains 1");
    assert_success(&reply, "queryResults 1");
    let reply = run_command(format!("summary {quoted_capture}"));
    assert_success(&reply, "frame 1 present 13#0 image 2");
    let reply = run_command(format!("timing {quoted_capture}"));
    assert_success(&reply, "timestamp-frequency 1");
    assert_success(&reply, "timestamps 1");
    assert_success(&reply, "queries 1");
    assert_success(&reply, "query 10 type 2 counters 1 values 1");
    assert_success(&reply, "5 10 0 1 1000000000");
    let reply = run_command(format!("events {quoted_capture}"));
    assert_success(
        &reply,
        "event 1 resolve-subresource #1:0 -> #2:0 format 0x1c",
    );
    assert_success(&reply, "event 8 marker \"A\"");
}

#[test]
fn direct3d_timing_decodes_intermediate_query_results_for_reused_slot() {
    let dir = TempDir::new("query-reuse");
    let capture = dir.path().join("reuse.lcap");
    let query_heap = ObjectId::from_raw(10);
    let queue = ObjectId::from_raw(12);
    let readback = ObjectId::from_raw(1);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: readback,
            created: 1,
            resource: md::ResourceDesc {
                name: "readback".to_owned(),
                heap: md::HeapType::Readback,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size: 64 },
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::QueryHeap {
            id: query_heap,
            heap: md::QueryHeapDesc {
                query_type: 1,
                count: 1,
                node_mask: 0,
                flags: 0,
            },
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1_000_000_000,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::EndQuery {
                        heap: query_heap,
                        query_type: 2,
                        index: 0,
                    },
                    md::Command::ResolveQueryData {
                        heap: query_heap,
                        query_type: 2,
                        start_index: 0,
                        query_count: 1,
                        destination: readback,
                        destination_offset: 0,
                    },
                    md::Command::EndQuery {
                        heap: query_heap,
                        query_type: 2,
                        index: 0,
                    },
                    md::Command::ResolveQueryData {
                        heap: query_heap,
                        query_type: 2,
                        start_index: 0,
                        query_count: 1,
                        destination: readback,
                        destination_offset: 8,
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
        md::Record::QueryResult {
            frame: 1,
            result: md::QueryResult {
                heap: query_heap,
                query_type: 2,
                index: 0,
                event: 1,
                counters: 1,
                values: vec![100],
            },
        },
        md::Record::QueryResult {
            frame: 1,
            result: md::QueryResult {
                heap: query_heap,
                query_type: 2,
                index: 0,
                event: 3,
                counters: 1,
                values: vec![300],
            },
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let timing = run_command(format!("timing {}", quoted(&capture)));
    assert_eq!(timing.code, 0, "{}", timing.text);
    for expected in [
        "timestamp-frequency 1000000000",
        "1 10 0 100 100",
        "3 10 0 300 300",
        "timestamps 2",
        "queries 2",
        "query 10 type 2 counters 1 values 100",
        "query 10 type 2 counters 1 values 300",
    ] {
        assert!(
            timing.text.contains(expected),
            "missing {expected:?} in {}",
            timing.text
        );
    }
}

#[test]
fn direct3d_capture_reports_textures_pipelines_and_draw_events() {
    let dir = TempDir::new("pipeline");
    let capture = dir.path().join("pipeline.lcap");
    let texture = ObjectId::from_raw(3);
    let root = ObjectId::from_raw(20);
    let pipeline = ObjectId::from_raw(10);
    let heap = ObjectId::from_raw(30);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Resource {
            id: texture,
            created: 1,
            resource: md::ResourceDesc {
                name: "target".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 1,
                initial_state: 4,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Texture(md::TextureDesc {
                    dimension: md::TextureDimension::Texture2D,
                    width: 2,
                    height: 2,
                    depth_or_array_size: 1,
                    mip_levels: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    layout: 0,
                    layout_guid: None,
                    sampler_feedback_mip_region: [1, 1, 1],
                }),
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::RootSignature {
            id: root,
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: vec![1, 2, 3],
                library: None,
            },
        },
        md::Record::Pipeline {
            id: pipeline,
            pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
                root_signature: Some(root),
                cs: vec![9, 8, 7],
                node_mask: 0,
                cached_pso: vec![],
                flags: 0,
            })),
        },
        md::Record::DescriptorHeap {
            id: heap,
            heap: md::DescriptorHeapDesc {
                heap_type: 2,
                num_descriptors: 1,
                flags: 0,
                node_mask: 0,
                gpu_start: 0,
                increment: 0,
            },
        },
        md::Record::Descriptor {
            frame: 1,
            heap,
            index: 0,
            descriptor: md::Descriptor::RenderTargetView {
                resource: Some(texture),
                desc: None,
            },
        },
        md::Record::Queue {
            id: ObjectId::from_raw(40),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: ObjectId::from_raw(40),
                commands: vec![
                    md::Command::SetDescriptorHeaps { heaps: vec![heap] },
                    md::Command::SetGraphicsRootSignature {
                        root_signature: Some(root),
                    },
                    md::Command::SetPipelineState {
                        pipeline: Some(pipeline),
                    },
                    md::Command::SetGraphicsRootDescriptorTable {
                        root_parameter: 0,
                        base: md::DescriptorRef { heap, index: 0 },
                    },
                    md::Command::OMSetRenderTargets {
                        render_targets: vec![md::DescriptorRef { heap, index: 0 }],
                        depth_stencil: None,
                    },
                    md::Command::ClearRenderTargetView {
                        view: md::DescriptorRef { heap, index: 0 },
                        color: [0.0, 0.0, 0.0, 1.0],
                        rects: vec![],
                    },
                    md::Command::DrawInstanced {
                        vertex_count_per_instance: 3,
                        instance_count: 1,
                        start_vertex_location: 0,
                        start_instance_location: 0,
                    },
                    md::Command::Dispatch { x: 1, y: 1, z: 1 },
                ],
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: texture,
            data: vec![1; 16],
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!("resources {quoted_capture} --kind image"));
    assert_success(
        &reply,
        "resource 3 kind texture2d extent 2x2x1 mips 1 format 0x1c",
    );
    assert_success(&reply, "resource 3 sampler-feedback-mip-region 1x1x1");
    assert_success(&reply, "resources 1");
    let reply = run_command(format!("resources {quoted_capture} --kind buffer"));
    assert_success(&reply, "resources 0");
    let reply = run_command(format!("events {quoted_capture} --draws"));
    assert_success(&reply, "event 7 draw vertices 3");
    assert_success(&reply, "event 8 dispatch 1 1 1");
    assert_success(&reply, "events 2");
    let reply = run_command(format!("events {quoted_capture}"));
    assert_success(&reply, "event 1 heaps #30");
    assert_success(&reply, "event 5 render-targets #30:0 depth none");
    assert_success(&reply, "event 6 clear-render-target #30:0");
    let reply = run_command(format!("validate {quoted_capture}"));
    assert_success(&reply, "rootSignatures 1");
    assert_success(&reply, "pipelines 1");
    assert_success(&reply, "descriptorHeaps 1");
    assert_success(&reply, "descriptors 1");
    let draw = run_command(format!("draw {quoted_capture} 7"));
    assert_success(&draw, "frame 1 event 7");
    assert_success(
        &draw,
        "command draw vertices 3 instances 1 first 0 first-instance 0",
    );
    assert_success(&draw, "pipeline 10");
    assert_success(&draw, "pipeline-compute cs=3 root=#20 flags=0x0 nodeMask=0");
    assert_success(&draw, "render-targets #30:0(resource #3) depth none");
    assert_success(&draw, "state-object none");
    let usage = run_command(format!("usage {quoted_capture} 3"));
    assert_success(&usage, "resource 3 texture2d target");
    assert_success(&usage, "5 state render-targets #30:0 depth none");
    assert_success(&usage, "6 write clear-render-target #30:0");
    assert_success(
        &usage,
        "7 write draw vertices 3 instances 1 first 0 first-instance 0",
    );
    let shaders = run_command(format!("shaders {quoted_capture}"));
    assert_success(&shaders, "pipeline:10 cs 3 -");
    assert_success(&shaders, "shaders 1");
    let dump = dir.path().join("dxil");
    let shaders = run_command(format!("shaders {quoted_capture} --dump {}", quoted(&dump)));
    assert_success(&shaders, "shaders 1");
    assert_eq!(
        std::fs::read(dump.join("pipeline-10-cs.dxil")).unwrap(),
        vec![9, 8, 7]
    );
    let out = dir.path().join("texture.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 3 --stage end --out {}",
        quoted(&out)
    ));
    assert_success(&reply, "16B texture2d");
    assert_eq!(std::fs::read(&out).unwrap(), vec![1; 16]);
    let png = dir.path().join("texture.png");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 3 --stage end --out {}",
        quoted(&png)
    ));
    assert_success(&reply, "png");
    let png_bytes = std::fs::read(&png).unwrap();
    assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    let reply = run_command(format!(
        "content {quoted_capture} --resource 3 --stage end --aspect depth --out {}",
        quoted(&dir.path().join("bad.png"))
    ));
    assert_failure(&reply, "has no depth aspect");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 3 --stage end --mip 1 --out {}",
        quoted(&dir.path().join("bad.raw"))
    ));
    assert_failure(&reply, "has no mip 1 layer 0");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 3 --stage end --sample 1 --out {}",
        quoted(&dir.path().join("bad.raw"))
    ));
    assert_failure(&reply, "has no captured sample 1");
    let exported = dir.path().join("texture-dir");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 3 --stage end --dir {}",
        quoted(&exported)
    ));
    assert_success(&reply, "files=1 size=16B");
    assert!(exported.join("3-mip0-layer0-plane0-color.raw").is_file());
    let stats = run_command(format!("stats {quoted_capture} --resource 3"));
    assert_success(
        &stats,
        "resource 3 texture2d target stage=end format=VK_FORMAT_R8G8B8A8_UNORM aspect=color extent=2x2x1 mip=0 layer=0 sample=0",
    );
    assert_success(&stats, "pixels=4 nonzeroPixels=4 bounds=0,0,0..1,1,0");
    assert_success(
        &stats,
        "channel r min=0.003922 max=0.003922 mean=0.003922 nonzero=4 nan=0 posInf=0 negInf=0",
    );
}

#[test]
fn direct3d_content_recombines_multiplanar_planes() {
    let dir = TempDir::new("recombine");
    let capture = dir.path().join("nv12.lcap");
    let texture = ObjectId::from_raw(1);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: texture,
            created: 1,
            resource: md::ResourceDesc {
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
                    width: 2,
                    height: 2,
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
            },
        },
        md::Record::Queue {
            id: ObjectId::from_raw(10),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: ObjectId::from_raw(10),
                commands: Vec::new(),
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: texture,
            data: vec![16, 16, 235, 235, 128, 128],
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let raw = dir.path().join("rgb.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --aspect planes --out {}",
        quoted(&raw)
    ));
    assert_success(&reply, "16B");
    let pixels = std::fs::read(&raw).unwrap();
    assert_eq!(pixels.len(), 16);
    assert!(pixels[..3].iter().all(|value| *value <= 2), "{pixels:?}");
    assert_eq!(pixels[3], 255);
    assert!(
        pixels[8..11].iter().all(|value| *value >= 253),
        "{pixels:?}"
    );
    assert_eq!(pixels[11], 255);
    let png = dir.path().join("rgb.png");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --aspect planes --out {}",
        quoted(&png)
    ));
    assert_success(&reply, "png");
    assert!(
        std::fs::read(&png)
            .unwrap()
            .starts_with(&[0x89, b'P', b'N', b'G'])
    );
    let plane = dir.path().join("uv.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --aspect plane1 --out {}",
        quoted(&plane)
    ));
    assert_success(&reply, "2B");
    assert_eq!(std::fs::read(&plane).unwrap(), vec![128, 128]);
    let luma = dir.path().join("luma.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --aspect plane0 --out {}",
        quoted(&luma)
    ));
    assert_success(&reply, "4B");
    assert_eq!(std::fs::read(&luma).unwrap(), vec![16, 16, 235, 235]);
}

#[test]
fn direct3d_reports_neutral_geometry_and_indirect_draws() {
    let dir = TempDir::new("geometry");
    let capture = dir.path().join("geometry.lcap");
    let queue = ObjectId::from_raw(20);
    let pipeline = ObjectId::from_raw(10);
    let mut vertices = Vec::new();
    for vertex in [[1.0f32, 2.0], [3.0, 4.0], [5.0, 6.0]] {
        for component in vertex {
            vertices.extend_from_slice(&component.to_le_bytes());
        }
    }
    let indices: Vec<u8> = [2u16, 1, 0]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut arguments = Vec::new();
    for word in [3u32, 1, 0, 0, 0] {
        arguments.extend_from_slice(&word.to_le_bytes());
    }
    let buffer = |id, size| md::Record::Resource {
        id: ObjectId::from_raw(id),
        created: 1,
        resource: md::ResourceDesc {
            name: String::new(),
            heap: md::HeapType::Default,
            heap_flags: 0,
            alignment: 0,
            flags: 0,
            initial_state: 0,
            initial_layout: None,
            castable_formats: Vec::new(),
            clear: None,
            kind: md::ResourceKind::Buffer { size },
            placement: md::ResourcePlacement::Committed,
        },
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        buffer(1, 24),
        buffer(2, 6),
        buffer(3, 20),
        md::Record::CommandSignature {
            id: ObjectId::from_raw(9),
            signature: md::CommandSignature {
                root_signature: None,
                byte_stride: 20,
                node_mask: 0,
                arguments: vec![md::IndirectArgument::DrawIndexed],
            },
        },
        md::Record::Pipeline {
            id: pipeline,
            pipeline: md::PipelineDesc::Graphics(Box::new(md::GraphicsPipeline {
                root_signature: None,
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
                        blend_enable: false,
                        logic_op_enable: false,
                        src_blend: 0,
                        dest_blend: 0,
                        blend_op: 0,
                        src_blend_alpha: 0,
                        dest_blend_alpha: 0,
                        blend_op_alpha: 0,
                        logic_op: 0,
                        render_target_write_mask: 0xf,
                    }; 8],
                },
                sample_mask: 0xffff_ffff,
                rasterizer_state: md::RasterizerDesc {
                    fill_mode: 0,
                    cull_mode: 0,
                    front_counter_clockwise: false,
                    depth_bias: 0,
                    depth_bias_clamp: 0.0,
                    slope_scaled_depth_bias: 0.0,
                    depth_clip_enable: false,
                    multisample_enable: false,
                    antialiased_line_enable: false,
                    forced_sample_count: 0,
                    conservative_raster: 0,
                },
                depth_stencil_state: md::DepthStencilDesc {
                    depth_enable: false,
                    depth_write_mask: 0,
                    depth_func: 0,
                    stencil_enable: false,
                    stencil_read_mask: 0,
                    stencil_write_mask: 0,
                    front_face: md::DepthStencilOp {
                        stencil_fail_op: 0,
                        stencil_depth_fail_op: 0,
                        stencil_pass_op: 0,
                        stencil_func: 0,
                    },
                    back_face: md::DepthStencilOp {
                        stencil_fail_op: 0,
                        stencil_depth_fail_op: 0,
                        stencil_pass_op: 0,
                        stencil_func: 0,
                    },
                },
                input_layout: vec![md::InputElement {
                    semantic_name: "POSITION".to_owned(),
                    semantic_index: 0,
                    format: 16,
                    input_slot: 0,
                    aligned_byte_offset: 0,
                    input_slot_class: 0,
                    instance_data_step_rate: 0,
                }],
                ib_strip_cut_value: 0,
                primitive_topology_type: 1,
                num_render_targets: 0,
                rtv_formats: [0; 8],
                dsv_format: 0,
                sample_count: 1,
                sample_quality: 0,
                node_mask: 0,
                cached_pso: Vec::new(),
                flags: 0,
            })),
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::IASetVertexBuffers {
                        start_slot: 0,
                        views: vec![md::VertexBufferView {
                            resource: ObjectId::from_raw(1),
                            offset: 0,
                            size: 24,
                            stride: 8,
                        }],
                    },
                    md::Command::IASetIndexBuffer {
                        view: md::IndexBufferView {
                            resource: ObjectId::from_raw(2),
                            offset: 0,
                            size: 6,
                            format: 57,
                        },
                    },
                    md::Command::IASetPrimitiveTopology { topology: 4 },
                    md::Command::SetPipelineState {
                        pipeline: Some(pipeline),
                    },
                    md::Command::DrawIndexedInstanced {
                        index_count_per_instance: 3,
                        instance_count: 1,
                        start_index_location: 0,
                        base_vertex_location: 0,
                        start_instance_location: 0,
                    },
                    md::Command::ExecuteIndirect {
                        command_signature: ObjectId::from_raw(9),
                        max_command_count: 1,
                        argument_buffer: ObjectId::from_raw(3),
                        argument_buffer_offset: 0,
                        count_buffer: None,
                        count_buffer_offset: 0,
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(1),
            data: vertices,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(2),
            data: indices,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(3),
            data: arguments,
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let geometry = run_command(format!("geometry {quoted_capture} 5"));
    assert_eq!(geometry.code, 0, "{}", geometry.text);
    for expected in [
        "event 5 draw \"draw-indexed indices 3 instances 1 first-index 0 base-vertex 0 first-instance 0\"",
        "sub=0 of 1 indices elements=3 instances=1 firstInstance=0 firstElement=0 vertexOffset=0 instance=0 shown=3 skipped=0",
        "column location=0 binding=0 format=R32G32_SFLOAT components=2",
        "2 2 5,6",
        "1 1 3,4",
        "0 0 1,2",
    ] {
        assert!(
            geometry.text.contains(expected),
            "missing {expected:?} in {}",
            geometry.text
        );
    }
    let json = run_command(format!("geometry {quoted_capture} 5 --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["event"], 5);
    assert_eq!(parsed["draw"]["indexed"], true);
    assert_eq!(parsed["draw"]["elements"], 3);
    assert_eq!(
        parsed["draw"]["columns"][0]["format"],
        "VK_FORMAT_R32G32_SFLOAT"
    );
    assert_eq!(parsed["draw"]["rows"][2]["index"], 0);
    assert_eq!(parsed["draw"]["rows"][2]["values"][0][0], 1.0);
    assert_eq!(parsed["draw"]["rows"][2]["values"][0][1], 2.0);
    let indirect = run_command(format!("geometry {quoted_capture} 6"));
    assert_eq!(indirect.code, 0, "{}", indirect.text);
    assert!(
        indirect
            .text
            .contains("event 6 draw \"execute-indirect signature #9 max 1 args #3@0 count cpu\""),
        "{}",
        indirect.text
    );
    assert!(indirect.text.contains("shown=3"), "{}", indirect.text);
    let draw = run_command(format!("draw {quoted_capture} 5"));
    assert_eq!(draw.code, 0, "{}", draw.text);
    assert!(
        draw.text
            .contains("pipeline-graphics vs=1 ps=1 ds=0 hs=0 gs=0 root=none topology=1 fill=0 cull=0 depth=0/0/0 blend=0 samples=1x0 rtvs=0 dsv=0x0 inputs=1 flags=0x0 nodeMask=0"),
        "{}",
        draw.text
    );
}

#[test]
fn direct3d_geometry_uses_indirect_count_and_vertex_index_arguments() {
    let dir = TempDir::new("geometry-indirect");
    let capture = dir.path().join("geometry-indirect.lcap");
    let queue = ObjectId::from_raw(20);
    let pipeline = ObjectId::from_raw(10);
    let vertex_data = |base: f32| -> Vec<u8> {
        let mut bytes = Vec::new();
        for vertex in [
            [base, base + 1.0],
            [base + 2.0, base + 3.0],
            [base + 4.0, base + 5.0],
        ] {
            for component in vertex {
                bytes.extend_from_slice(&component.to_le_bytes());
            }
        }
        bytes
    };
    let indices: Vec<u8> = [2u16, 1, 0]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut arguments = Vec::new();
    for base in [0x2000u64, 0x1000u64] {
        arguments.extend_from_slice(&base.to_le_bytes());
        arguments.extend_from_slice(&24u32.to_le_bytes());
        arguments.extend_from_slice(&8u32.to_le_bytes());
        arguments.extend_from_slice(&0x3000u64.to_le_bytes());
        arguments.extend_from_slice(&6u32.to_le_bytes());
        arguments.extend_from_slice(&57u32.to_le_bytes());
        for word in [3u32, 1, 0, 0, 0] {
            arguments.extend_from_slice(&word.to_le_bytes());
        }
    }
    assert_eq!(arguments.len(), 104);
    let buffer = |id, size| md::Record::Resource {
        id: ObjectId::from_raw(id),
        created: 1,
        resource: md::ResourceDesc {
            name: String::new(),
            heap: md::HeapType::Default,
            heap_flags: 0,
            alignment: 0,
            flags: 0,
            initial_state: 0,
            initial_layout: None,
            castable_formats: Vec::new(),
            clear: None,
            kind: md::ResourceKind::Buffer { size },
            placement: md::ResourcePlacement::Committed,
        },
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        buffer(1, 24),
        buffer(2, 24),
        buffer(3, 6),
        buffer(4, 104),
        buffer(5, 4),
        buffer(6, 4),
        md::Record::BufferAddress {
            resource: ObjectId::from_raw(1),
            address: 0x1000,
        },
        md::Record::BufferAddress {
            resource: ObjectId::from_raw(2),
            address: 0x2000,
        },
        md::Record::BufferAddress {
            resource: ObjectId::from_raw(3),
            address: 0x3000,
        },
        md::Record::CommandSignature {
            id: ObjectId::from_raw(9),
            signature: md::CommandSignature {
                root_signature: None,
                byte_stride: 52,
                node_mask: 0,
                arguments: vec![
                    md::IndirectArgument::VertexBuffer { slot: 0 },
                    md::IndirectArgument::IndexBuffer,
                    md::IndirectArgument::DrawIndexed,
                ],
            },
        },
        md::Record::Pipeline {
            id: pipeline,
            pipeline: md::PipelineDesc::Graphics(Box::new(md::GraphicsPipeline {
                root_signature: None,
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
                        blend_enable: false,
                        logic_op_enable: false,
                        src_blend: 0,
                        dest_blend: 0,
                        blend_op: 0,
                        src_blend_alpha: 0,
                        dest_blend_alpha: 0,
                        blend_op_alpha: 0,
                        logic_op: 0,
                        render_target_write_mask: 0xf,
                    }; 8],
                },
                sample_mask: 0xffff_ffff,
                rasterizer_state: md::RasterizerDesc {
                    fill_mode: 0,
                    cull_mode: 0,
                    front_counter_clockwise: false,
                    depth_bias: 0,
                    depth_bias_clamp: 0.0,
                    slope_scaled_depth_bias: 0.0,
                    depth_clip_enable: false,
                    multisample_enable: false,
                    antialiased_line_enable: false,
                    forced_sample_count: 0,
                    conservative_raster: 0,
                },
                depth_stencil_state: md::DepthStencilDesc {
                    depth_enable: false,
                    depth_write_mask: 0,
                    depth_func: 0,
                    stencil_enable: false,
                    stencil_read_mask: 0,
                    stencil_write_mask: 0,
                    front_face: md::DepthStencilOp {
                        stencil_fail_op: 0,
                        stencil_depth_fail_op: 0,
                        stencil_pass_op: 0,
                        stencil_func: 0,
                    },
                    back_face: md::DepthStencilOp {
                        stencil_fail_op: 0,
                        stencil_depth_fail_op: 0,
                        stencil_pass_op: 0,
                        stencil_func: 0,
                    },
                },
                input_layout: vec![md::InputElement {
                    semantic_name: "POSITION".to_owned(),
                    semantic_index: 0,
                    format: 16,
                    input_slot: 0,
                    aligned_byte_offset: 0,
                    input_slot_class: 0,
                    instance_data_step_rate: 0,
                }],
                ib_strip_cut_value: 0,
                primitive_topology_type: 1,
                num_render_targets: 0,
                rtv_formats: [0; 8],
                dsv_format: 0,
                sample_count: 1,
                sample_quality: 0,
                node_mask: 0,
                cached_pso: Vec::new(),
                flags: 0,
            })),
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::IASetVertexBuffers {
                        start_slot: 0,
                        views: vec![md::VertexBufferView {
                            resource: ObjectId::from_raw(1),
                            offset: 0,
                            size: 24,
                            stride: 8,
                        }],
                    },
                    md::Command::SetPipelineState {
                        pipeline: Some(pipeline),
                    },
                    md::Command::ExecuteIndirect {
                        command_signature: ObjectId::from_raw(9),
                        max_command_count: 2,
                        argument_buffer: ObjectId::from_raw(4),
                        argument_buffer_offset: 0,
                        count_buffer: Some(ObjectId::from_raw(5)),
                        count_buffer_offset: 0,
                    },
                    md::Command::ExecuteIndirect {
                        command_signature: ObjectId::from_raw(9),
                        max_command_count: 2,
                        argument_buffer: ObjectId::from_raw(4),
                        argument_buffer_offset: 0,
                        count_buffer: Some(ObjectId::from_raw(6)),
                        count_buffer_offset: 0,
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(1),
            data: vertex_data(1.0),
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(2),
            data: vertex_data(11.0),
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(3),
            data: indices,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(4),
            data: arguments,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(5),
            data: 1u32.to_le_bytes().to_vec(),
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(6),
            data: 2u32.to_le_bytes().to_vec(),
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let first = run_command(format!("geometry {quoted_capture} 3"));
    assert_eq!(first.code, 0, "{}", first.text);
    assert!(first.text.contains("sub=0 of 1"), "{}", first.text);
    assert!(first.text.contains("2 2 15,16"), "{}", first.text);
    let both = run_command(format!("geometry {quoted_capture} 4"));
    assert_eq!(both.code, 0, "{}", both.text);
    assert!(both.text.contains("draws=2 indexed=true"), "{}", both.text);
    let second = run_command(format!("geometry {quoted_capture} 4 --sub 1"));
    assert_eq!(second.code, 0, "{}", second.text);
    assert!(second.text.contains("sub=1 of 2"), "{}", second.text);
    assert!(second.text.contains("2 2 5,6"), "{}", second.text);
}

#[test]
fn direct3d_reports_guid_texture_layout_resources() {
    let dir = TempDir::new("guid-layout");
    let capture = dir.path().join("guid-layout.lcap");
    let guid = [
        0xc7, 0x3c, 0x1b, 0x45, 0xce, 0x91, 0xfa, 0x49, 0xba, 0x67, 0x0d, 0xca, 0x71, 0x9c, 0xcb,
        0xb8,
    ];
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: ObjectId::from_raw(3),
            created: 1,
            resource: md::ResourceDesc {
                name: "guid".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: Some(0),
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Texture(md::TextureDesc {
                    dimension: md::TextureDimension::Texture2D,
                    width: 64,
                    height: 64,
                    depth_or_array_size: 1,
                    mip_levels: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    layout: md::TEXTURE_LAYOUT_GUID,
                    layout_guid: Some(guid),
                    sampler_feedback_mip_region: [0, 0, 0],
                }),
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::Queue {
            id: ObjectId::from_raw(20),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: ObjectId::from_raw(20),
                commands: Vec::new(),
            },
        },
        md::Record::FrameEnd(1),
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let reply = run_command(format!("resources {}", quoted(&capture)));
    assert_success(&reply, "resource 3 kind texture2d extent 64x64x1 mips 1");
    assert_success(
        &reply,
        "resource 3 layout guid 451b3cc7-91ce-49fa-ba67-0dca719ccbb8",
    );
}

#[test]
fn direct3d_inspection_lists_calls_submissions_timing_pipelines_and_screenshot() {
    let dir = TempDir::new("inspect-extended");
    let capture = dir.path().join("inspect.lcap");
    let upload = ObjectId::from_raw(1);
    let texture = ObjectId::from_raw(3);
    let root = ObjectId::from_raw(8);
    let query_heap = ObjectId::from_raw(10);
    let fence = ObjectId::from_raw(11);
    let queue = ObjectId::from_raw(12);
    let swapchain = ObjectId::from_raw(13);
    let pipeline = ObjectId::from_raw(20);
    let pixel = vec![10u8, 20, 30, 255];
    let mut image = Vec::new();
    for _ in 0..4 {
        image.extend_from_slice(&pixel);
    }
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: upload,
            created: 1,
            resource: md::ResourceDesc {
                name: "upload".to_owned(),
                heap: md::HeapType::Upload,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size: 64 },
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::Resource {
            id: texture,
            created: 1,
            resource: md::ResourceDesc {
                name: "target".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 1,
                initial_state: 4,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Texture(md::TextureDesc {
                    dimension: md::TextureDimension::Texture2D,
                    width: 2,
                    height: 2,
                    depth_or_array_size: 1,
                    mip_levels: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    layout: 0,
                    layout_guid: None,
                    sampler_feedback_mip_region: [0, 0, 0],
                }),
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::RootSignature {
            id: root,
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: vec![1, 2, 3],
                library: None,
            },
        },
        md::Record::Pipeline {
            id: pipeline,
            pipeline: md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
                root_signature: Some(root),
                cs: vec![9, 8, 7],
                node_mask: 0,
                cached_pso: vec![],
                flags: 0,
            })),
        },
        md::Record::QueryHeap {
            id: query_heap,
            heap: md::QueryHeapDesc {
                query_type: 1,
                count: 1,
                node_mask: 0,
                flags: 0,
            },
        },
        md::Record::Fence {
            id: fence,
            fence: md::FenceDesc {
                initial_value: 0,
                flags: 0,
            },
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 10_000_000,
        },
        md::Record::Swapchain {
            id: swapchain,
            swapchain: md::SwapchainDesc {
                width: 2,
                height: 2,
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
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::EnhancedBarriers {
                        barriers: vec![
                            md::EnhancedBarrier::Global {
                                sync_before: 1,
                                sync_after: 1,
                                access_before: 0,
                                access_after: 0,
                            },
                            md::EnhancedBarrier::Buffer {
                                resource: upload,
                                offset: 0,
                                size: u64::MAX,
                                sync_before: 1,
                                sync_after: 512,
                                access_before: 0,
                                access_after: 2048,
                            },
                            md::EnhancedBarrier::Texture {
                                resource: texture,
                                range: md::BarrierSubresourceRange {
                                    index_or_first_mip: u32::MAX,
                                    num_mip_levels: 0,
                                    first_array_slice: 0,
                                    num_array_slices: 0,
                                    first_plane: 0,
                                    num_planes: 0,
                                },
                                sync_before: 1,
                                sync_after: 64,
                                access_before: 0,
                                access_after: 8,
                                layout_before: 0,
                                layout_after: 2,
                                flags: 0,
                            },
                        ],
                    },
                    md::Command::OMSetDepthBounds {
                        min_depth: 0.25,
                        max_depth: 0.75,
                    },
                    md::Command::SetSamplePositions {
                        samples_per_pixel: 4,
                        pixels: 1,
                        positions: vec![md::SamplePosition { x: -2, y: -2 }],
                    },
                    md::Command::ResolveSubresourceRegion {
                        destination: texture,
                        destination_subresource: 0,
                        destination_x: 0,
                        destination_y: 0,
                        source: upload,
                        source_subresource: 0,
                        source_rect: None,
                        format: 28,
                        resolve_mode: 1,
                    },
                    md::Command::SetViewInstanceMask { mask: 0xff },
                    md::Command::RSSetShadingRate {
                        base: 2,
                        combiners: Some([1, 2]),
                    },
                    md::Command::RSSetShadingRateImage {
                        resource: Some(texture),
                    },
                    md::Command::DispatchMesh { x: 2, y: 3, z: 4 },
                    md::Command::WriteBufferImmediate {
                        values: vec![md::BufferImmediateWrite {
                            resource: upload,
                            offset: 0,
                            value: 7,
                        }],
                        modes: vec![1],
                    },
                    md::Command::OMSetFrontAndBackStencilRef { front: 1, back: 2 },
                    md::Command::RSSetDepthBias {
                        depth_bias: 1.0,
                        depth_bias_clamp: 2.0,
                        slope_scaled_depth_bias: 3.0,
                    },
                    md::Command::IASetIndexBufferStripCutValue { value: 1 },
                    md::Command::EndQuery {
                        heap: query_heap,
                        query_type: 2,
                        index: 0,
                    },
                ],
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::HostWrite {
                resource: upload,
                offset: 0,
                data: vec![9, 9, 9, 9],
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Signal {
                queue,
                fence,
                value: 3,
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Wait {
                queue,
                fence,
                value: 2,
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Marker {
                queue,
                marker: md::Marker {
                    kind: md::MarkerKind::Begin,
                    metadata: 5,
                    data: vec![65],
                },
            },
        },
        md::Record::Present {
            frame: 1,
            present: md::Present {
                swapchain,
                image_index: 0,
                image: texture,
                sync_interval: 1,
                flags: 0,
            },
        },
        md::Record::FrameEnd(1),
        md::Record::QueryResult {
            frame: 1,
            result: md::QueryResult {
                heap: query_heap,
                query_type: 2,
                index: 0,
                event: 13,
                counters: 1,
                values: vec![1_000_000],
            },
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: texture,
            data: image.clone(),
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let events = run_command(format!("events {quoted_capture}"));
    assert_success(&events, "event 1 barriers 3 global sync");
    assert_success(&events, "event 4 resolve-region #1:0@0,0 -> #3:0");
    assert_success(&events, "event 8 dispatch-mesh 2 3 4");
    assert_success(
        &events,
        "event 9 write-buffer-immediate count 1 modes 1 values #1@0=0x7",
    );
    let calls = run_command(format!("events {quoted_capture} --calls"));
    assert_success(&calls, "seq queue depth call");
    assert_success(&calls, "1 q12 0 barriers 3");
    assert_success(&calls, "1 q12 0 dispatch-mesh 2 3 4");
    assert_success(&calls, "2 host 0 host-write 1@0 bytes 4");
    assert_success(&calls, "3 q12 0 signal fence 11 value 3");
    assert_success(&calls, "4 q12 0 wait fence 11 value 2");
    assert_success(&calls, "5 q12 0 marker-begin metadata 5 bytes 1");
    let submissions = run_command(format!("submissions {quoted_capture}"));
    assert_success(&submissions, "1 execute 12 commands 13");
    assert_success(&submissions, "2 host-write host 1@0 bytes 4");
    assert_success(
        &submissions,
        "6 present - swapchain 13 image 3 image-index 0",
    );
    let timing = run_command(format!("timing {quoted_capture}"));
    assert_success(&timing, "timestamp-frequency 10000000");
    assert_success(&timing, "13 10 0 1000000 100000");
    assert_success(&timing, "timestamps 1");
    let pipelines = run_command(format!("pipelines {quoted_capture}"));
    assert_success(&pipelines, "id kind stages detail");
    assert_success(&pipelines, "20 compute cs=3 root=8 flags=0x0 nodeMask=0");
    let png = dir.path().join("shot.png");
    let reply = run_command(format!("content {quoted_capture} --out {}", quoted(&png)));
    assert_success(&reply, "png");
    assert!(
        std::fs::read(&png)
            .unwrap()
            .starts_with(&[0x89, b'P', b'N', b'G'])
    );
    let raw = dir.path().join("shot.raw");
    let reply = run_command(format!("content {quoted_capture} --out {}", quoted(&raw)));
    assert_success(&reply, "16B");
    assert_eq!(std::fs::read(&raw).unwrap(), image);
    let history = run_command(format!("history {quoted_capture} 0 0"));
    assert_success(&history, "image 3 VK_FORMAT_R8G8B8A8_UNORM 2x2 pixel 0,0");
    assert_success(&history, "mip=0 layer=0 aspect=color samples=1 writers=1");
    assert_success(&history, "initial unknown");
    assert_success(&history, "event 4 resolve-region");
    assert_success(&history, "outcome=unprobed");
    assert_success(&history, "end (0.04,0.08,0.12,1)");
    assert_success(&history, "firstChange -");
    let history_buffer = run_command(format!("history {quoted_capture} 0 0 --resource 1"));
    assert_failure(&history_buffer, "is a buffer and has no pixels");
    let history_outside = run_command(format!("history {quoted_capture} 2 0"));
    assert_failure(&history_outside, "pixel 2,0 is outside 2x2 mip 0");
}

#[test]
fn direct3d_content_exports_multisample_samples_and_depth_stencil_planes() {
    let dir = TempDir::new("multisample-content");
    let capture = dir.path().join("multisample.lcap");
    let color = ObjectId::from_raw(6);
    let depth = ObjectId::from_raw(7);
    let queue = ObjectId::from_raw(10);
    let texture = |id, format, sample_count, flags| md::Record::Resource {
        id,
        created: 1,
        resource: md::ResourceDesc {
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
                width: 2,
                height: 2,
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
        },
    };
    let mut color_data = Vec::new();
    for sample in 0..4u8 {
        color_data.extend_from_slice(&[0x11 * (sample + 1); 16]);
    }
    let mut depth_data = vec![1u8; 16];
    depth_data.extend_from_slice(&[2u8; 4]);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        texture(color, 28, 4, 1),
        texture(depth, 45, 1, md::RESOURCE_FLAG_ALLOW_DEPTH_STENCIL),
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: Vec::new(),
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: color,
            data: color_data,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: depth,
            data: depth_data,
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let sample = dir.path().join("sample.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 6 --frame 1 --stage end --sample 2 --out {}",
        quoted(&sample)
    ));
    assert_success(&reply, "16B texture2d");
    assert_eq!(std::fs::read(&sample).unwrap(), vec![0x33; 16]);
    let reply = run_command(format!(
        "content {quoted_capture} --resource 6 --frame 1 --stage end --sample 4 --out {}",
        quoted(&dir.path().join("bad.raw"))
    ));
    assert_failure(&reply, "has no captured sample 4");
    let exported = dir.path().join("samples");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 6 --frame 1 --stage end --dir {}",
        quoted(&exported)
    ));
    assert_success(&reply, "files=4 size=64B");
    assert_eq!(
        std::fs::read(exported.join("6-mip0-layer0-sample1-plane0-color.raw")).unwrap(),
        vec![0x22; 16]
    );
    assert_eq!(
        std::fs::read(exported.join("6-mip0-layer0-sample3-plane0-color.raw")).unwrap(),
        vec![0x44; 16]
    );
    let depth_raw = dir.path().join("depth.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 7 --frame 1 --stage end --aspect depth --out {}",
        quoted(&depth_raw)
    ));
    assert_success(&reply, "16B texture2d");
    assert_eq!(std::fs::read(&depth_raw).unwrap(), vec![1u8; 16]);
    let stencil_raw = dir.path().join("stencil.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 7 --frame 1 --stage end --aspect stencil --out {}",
        quoted(&stencil_raw)
    ));
    assert_success(&reply, "4B texture2d");
    assert_eq!(std::fs::read(&stencil_raw).unwrap(), vec![2u8; 4]);
    let planes = dir.path().join("planes");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 7 --frame 1 --stage end --dir {}",
        quoted(&planes)
    ));
    assert_success(&reply, "files=2 size=20B");
    assert!(planes.join("7-mip0-layer0-plane0-depth.raw").is_file());
    assert!(planes.join("7-mip0-layer0-plane1-stencil.raw").is_file());
}

#[test]
fn direct3d_inspection_lists_stream_pipelines_state_objects_and_raytracing_events() {
    let dir = TempDir::new("raytracing-inspect");
    let capture = dir.path().join("raytracing.lcap");
    let resource = ObjectId::from_raw(1);
    let root = ObjectId::from_raw(8);
    let state_object = ObjectId::from_raw(9);
    let pipeline = ObjectId::from_raw(10);
    let queue = ObjectId::from_raw(20);
    let address = md::BufferAddress {
        resource,
        offset: 0,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: resource,
            created: 1,
            resource: md::ResourceDesc {
                name: "scene".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: md::RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE,
                initial_state: 0x400000,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size: 4096 },
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::BufferAddress {
            resource,
            address: 0x1000_0000,
        },
        md::Record::RootSignature {
            id: root,
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: vec![1, 2, 3],
                library: None,
            },
        },
        md::Record::StateObject {
            id: state_object,
            state_object: md::StateObject {
                base: None,
                desc: md::StateObjectDesc {
                    object_type: 3,
                    roots: vec![0, 1],
                    subobjects: vec![
                        md::StateSubobject::GlobalRootSignature {
                            root_signature: Some(root),
                        },
                        md::StateSubobject::HitGroup {
                            export_name: "HitGroup".to_owned(),
                            kind: 0,
                            any_hit: None,
                            closest_hit: Some("ClosestHit".to_owned()),
                            intersection: None,
                        },
                    ],
                },
            },
        },
        md::Record::StateObjectIdentifier(md::StateObjectIdentifier {
            state_object,
            kind: md::IdentifierKind::Shader,
            name: "RayGen".to_owned(),
            data: vec![7; 32],
        }),
        md::Record::Pipeline {
            id: pipeline,
            pipeline: md::PipelineDesc::Stream(Box::new(md::StreamPipeline {
                subobjects: vec![
                    md::PipelineSubobject::RootSignature {
                        root_signature: Some(root),
                    },
                    md::PipelineSubobject::AmplificationShader(vec![1, 2]),
                    md::PipelineSubobject::MeshShader(vec![3, 4, 5]),
                    md::PipelineSubobject::PixelShader(vec![6]),
                    md::PipelineSubobject::Flags(1),
                    md::PipelineSubobject::NodeMask(2),
                ],
            })),
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::BuildRaytracingAccelerationStructure {
                        build: md::AccelerationStructureBuild {
                            destination: address,
                            inputs: md::AccelerationStructureInputs::BottomLevel {
                                flags: 4,
                                descs_layout: 0,
                                geometries: vec![md::AccelerationStructureGeometry::Triangles {
                                    flags: 1,
                                    triangles: md::TrianglesGeometry {
                                        transform: None,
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
                                }],
                            },
                            source: None,
                            scratch: Some(address),
                            postbuild: vec![],
                        },
                    },
                    md::Command::SetProgram {
                        program: md::SetProgram::WorkGraph {
                            program_identifier: md::ProgramIdentifier {
                                opaque_data: [1; 4],
                            },
                            flags: 1,
                            backing_memory: Some(md::BufferRange {
                                address,
                                size: 4096,
                            }),
                            node_local_root_arguments_table: None,
                        },
                    },
                    md::Command::SetStateObject {
                        state_object: Some(state_object),
                    },
                    md::Command::DispatchRays {
                        desc: md::DispatchRaysDesc {
                            ray_generation: Some(md::BufferRange { address, size: 32 }),
                            miss: None,
                            hit_group: None,
                            callable: None,
                            width: 2,
                            height: 3,
                            depth: 1,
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
                    md::Command::DispatchMesh { x: 1, y: 1, z: 1 },
                ],
            },
        },
        md::Record::FrameEnd(1),
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let events = run_command(format!("events {quoted_capture}"));
    assert_success(
        &events,
        "event 1 build-as bottom geometries 1 flags 0x4 -> #1@0 postbuild 0",
    );
    assert_success(&events, "event 2 set-program work-graph flags 0x1");
    assert_success(&events, "event 3 set-state-object #9");
    assert_success(
        &events,
        "event 4 dispatch-rays 2x3x1 raygen true miss false hit-group false callable false",
    );
    assert_success(
        &events,
        "event 5 dispatch-graph node-cpu entrypoint 1 records 2",
    );
    let draws = run_command(format!("events {quoted_capture} --draws"));
    assert_success(&draws, "event 4 dispatch-rays");
    assert_success(&draws, "event 5 dispatch-graph");
    assert_success(&draws, "event 6 dispatch-mesh 1 1 1");
    assert_success(&draws, "events 3");
    let used = run_command(format!("resources {quoted_capture} --event 1"));
    assert_success(&used, "resource 1 kind buffer");
    assert_success(&used, "resources 1");
    let pipelines = run_command(format!("pipelines {quoted_capture}"));
    assert_success(
        &pipelines,
        "10 stream as=2 ms=3 ps=1 root=8 flags=0x1 nodeMask=2",
    );
    let summary = run_command(format!("summary {quoted_capture}"));
    assert_success(&summary, "stateObjects 1");
    assert_success(&summary, "stateObjectIdentifiers 1");
    assert_success(&summary, "bufferAddresses 1");
    let validated = run_command(format!("validate {quoted_capture}"));
    assert_success(&validated, "stateObjects 1");
    assert_success(&validated, "bufferAddresses 1");
}

#[test]
fn shader_trace_accepts_direct3d_mesh_stage_and_reports_event_mismatch() {
    let dir = TempDir::new("trace-stage");
    let capture = dir.path().join("capture.lmp");
    write_direct3d_capture(&capture, None);
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!(
        "trace {quoted_capture} 1 --stage mesh --invocation 0 0 0"
    ));
    assert_failure(
        &reply,
        "Direct3D 12 mesh shader trace requires a DispatchMesh event, but event 1 is not a mesh dispatch",
    );
    let reply = run_command(format!(
        "trace {quoted_capture} 1 --stage task --invocation 0 0 0"
    ));
    assert_failure(
        &reply,
        "Direct3D 12 task shader trace requires a DispatchMesh event, but event 1 is not a mesh dispatch",
    );
    let reply = run_command(format!("trace {quoted_capture} 1 --stage vertex"));
    assert_failure(&reply, "vertex tracing requires --vertex");
}

#[test]
fn direct3d_preview_commands_report_mlir_gpu_copy_descriptors_and_indirect_rtas() {
    let dir = TempDir::new("preview-commands");
    let capture = dir.path().join("preview.lcap");
    let address = md::BufferAddress {
        resource: ObjectId::from_raw(1),
        offset: 16,
    };
    let limits = md::RtAsClusterLimits {
        max_arg_count: 1,
        max_geometry_index_value: 1,
        max_unique_geometry_index_and_flags_count_per_cluster: 1,
        max_triangle_count_per_cluster: 256,
        max_unique_vertex_index_count_per_cluster: 256,
        max_total_triangle_count: 256,
        max_sum_of_unique_vertex_index_counts: 256,
        max_opacity_micromap_indices_per_cluster: 0,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: ObjectId::from_raw(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "indirect".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size: 256 },
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::DescriptorHeap {
            id: ObjectId::from_raw(9),
            heap: md::DescriptorHeapDesc {
                heap_type: 0,
                num_descriptors: 8,
                flags: 1,
                node_mask: 0,
                gpu_start: 0,
                increment: 0,
            },
        },
        md::Record::Descriptor {
            frame: 1,
            heap: ObjectId::from_raw(9),
            index: 0,
            descriptor: md::Descriptor::ShaderResourceView {
                resource: Some(ObjectId::from_raw(1)),
                desc: None,
            },
        },
        md::Record::Queue {
            id: ObjectId::from_raw(20),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: ObjectId::from_raw(20),
                commands: vec![
                    md::Command::SetProgram {
                        program: md::SetProgram::MlirProgram {
                            program_identifier: md::ProgramIdentifier {
                                opaque_data: [0; 4],
                            },
                            flags: 0,
                        },
                    },
                    md::Command::DispatchGraph {
                        input: md::DispatchGraphInput::MlirProgram(vec![
                            md::MlirProgramBinding {
                                bind_point_index: 0,
                                flags: 0,
                                value: md::MlirProgramBindingValue::GpuVirtualAddress(
                                    md::BufferRange { address, size: 64 },
                                ),
                            },
                            md::MlirProgramBinding {
                                bind_point_index: 1,
                                flags: 0,
                                value: md::MlirProgramBindingValue::GpuDescriptor(
                                    md::DescriptorRef {
                                        heap: ObjectId::from_raw(9),
                                        index: 0,
                                    },
                                ),
                            },
                        ]),
                    },
                    md::Command::CopyDescriptors {
                        heap_type: 0,
                        ranges: vec![md::CopyDescriptorsRange {
                            num_descriptors: 2,
                            destination: md::DescriptorRef {
                                heap: ObjectId::from_raw(9),
                                index: 2,
                            },
                            source: md::DescriptorRef {
                                heap: ObjectId::from_raw(9),
                                index: 0,
                            },
                        }],
                    },
                    md::Command::EnhancedBarriers {
                        barriers: vec![md::EnhancedBarrier::DescriptorHeap {
                            descriptor: md::DescriptorRef {
                                heap: ObjectId::from_raw(9),
                                index: 0,
                            },
                            num_descriptors: 4,
                            sync_before: 0x4,
                            sync_after: 0x8,
                            access_before: 0x10,
                            access_after: 0x80,
                        }],
                    },
                    md::Command::ExecuteIndirectRtasOperations {
                        flags: 0,
                        operations: vec![md::RtAsOperationDesc {
                            inputs: md::RtAsOperationInputs::BuildClasFromTriangles {
                                cluster_limits: limits,
                                flags: 0x404,
                                mode: 1,
                                vertex_format: 14,
                                index_format: 2,
                                geometry_index_and_flags_index_format: 2,
                                opacity_micromap_index_format: 2,
                                position_parameter: 8,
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
                        }],
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let events = run_command(format!("events {quoted_capture}"));
    assert_success(&events, "event 1 set-program mlir flags 0x0");
    assert_success(&events, "event 2 dispatch-graph mlir bindings 2");
    assert_success(
        &events,
        "event 3 copy-descriptors type 0 ranges 1 descriptors 2",
    );
    assert_success(&events, "event 4 barriers 1 descriptor-heap #9:0 count 4");
    assert_success(
        &events,
        "event 5 execute-indirect-rtas count 1 flags 0x0 first 0x2",
    );
    let usage = run_command(format!("usage {quoted_capture} 1"));
    assert_success(&usage, "dispatch-graph mlir bindings 2");
    assert_success(&usage, "execute-indirect-rtas count 1");
    let validated = run_command(format!("validate {quoted_capture}"));
    assert_success(&validated, "valid");
}

#[test]
fn direct3d_object_named_record_updates_resource_name() {
    let dir = TempDir::new("object-named");
    let capture = dir.path().join("named.lcap");
    let resource = ObjectId::from_raw(1);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md::Record::Resource {
            id: resource,
            created: 1,
            resource: md::ResourceDesc {
                name: String::new(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Buffer { size: 8 },
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::ObjectNamed {
            id: resource,
            name: "gbuffer-color".to_owned(),
        },
        md::Record::Queue {
            id: ObjectId::from_raw(10),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: ObjectId::from_raw(10),
                commands: Vec::new(),
            },
        },
        md::Record::FrameEnd(1),
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let resources = run_command(format!("resources {quoted_capture}"));
    assert_eq!(resources.code, 0, "{}", resources.text);
    assert!(
        resources
            .text
            .contains("resource 1 kind buffer size 8B heap default state 0x0 name gbuffer-color"),
        "{}",
        resources.text
    );
}

#[test]
fn direct3d_stack_reports_event_and_resource_module_offsets() {
    let dir = TempDir::new("stack");
    let capture = dir.path().join("capture.lcap");
    write_direct3d_capture(&capture, None);
    let quoted_capture = quoted(&capture);
    let event = run_command(format!("stack {quoted_capture} --event 2"));
    assert_success(&event, "event 2 stack 2");
    assert_success(&event, "probe.exe+0x2200");
    assert_success(&event, "renderer.dll+0x3300");
    let resource = run_command(format!("stack {quoted_capture} --resource 2"));
    assert_success(&resource, "resource 2 stack 1");
    assert_success(&resource, "probe.exe+0x1100");
    let missing = run_command(format!("stack {quoted_capture} --resource 1"));
    assert_failure(&missing, "no call stack recorded for resource 1");
    let missing = run_command(format!("stack {quoted_capture} --event 9"));
    assert_failure(&missing, "has no event 9");
    let missing = run_command(format!("stack {quoted_capture} --resource 99"));
    assert_failure(&missing, "missing");
}

#[test]
fn direct3d_state_object_generic_program_geometry_and_draw_resolution() {
    let dir = TempDir::new("state-program-geometry");
    let capture = dir.path().join("state-program.lcap");
    let queue = ObjectId::from_raw(20);
    let state_object = ObjectId::from_raw(9);
    let identifier = md::ProgramIdentifier {
        opaque_data: [0x0102030405060708, 2, 3, 4],
    };
    let mut identifier_bytes = Vec::new();
    for word in identifier.opaque_data {
        identifier_bytes.extend_from_slice(&word.to_le_bytes());
    }
    let mut vertices = Vec::new();
    for vertex in [[1.0f32, 2.0], [3.0, 4.0], [5.0, 6.0]] {
        for component in vertex {
            vertices.extend_from_slice(&component.to_le_bytes());
        }
    }
    let indices: Vec<u8> = [2u16, 1, 0]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let buffer = |id, size| md::Record::Resource {
        id: ObjectId::from_raw(id),
        created: 1,
        resource: md::ResourceDesc {
            name: String::new(),
            heap: md::HeapType::Default,
            heap_flags: 0,
            alignment: 0,
            flags: 0,
            initial_state: 0,
            initial_layout: None,
            castable_formats: Vec::new(),
            clear: None,
            kind: md::ResourceKind::Buffer { size },
            placement: md::ResourcePlacement::Committed,
        },
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        buffer(1, 24),
        buffer(2, 6),
        md::Record::StateObject {
            id: state_object,
            state_object: md::StateObject {
                base: None,
                desc: md::StateObjectDesc {
                    object_type: 4,
                    roots: vec![2],
                    subobjects: vec![
                        md::StateSubobject::Graphics(Box::new(md::PipelineSubobject::InputLayout(
                            vec![md::InputElement {
                                semantic_name: "POSITION".to_owned(),
                                semantic_index: 0,
                                format: 16,
                                input_slot: 0,
                                aligned_byte_offset: 0,
                                input_slot_class: 0,
                                instance_data_step_rate: 0,
                            }],
                        ))),
                        md::StateSubobject::Graphics(Box::new(
                            md::PipelineSubobject::IbStripCutValue(0),
                        )),
                        md::StateSubobject::GenericProgram {
                            program_name: "main".to_owned(),
                            exports: Vec::new(),
                            subobjects: vec![0, 1],
                        },
                    ],
                },
            },
        },
        md::Record::StateObjectIdentifier(md::StateObjectIdentifier {
            state_object,
            kind: md::IdentifierKind::Program,
            name: "main".to_owned(),
            data: identifier_bytes,
        }),
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::IASetVertexBuffers {
                        start_slot: 0,
                        views: vec![md::VertexBufferView {
                            resource: ObjectId::from_raw(1),
                            offset: 0,
                            size: 24,
                            stride: 8,
                        }],
                    },
                    md::Command::IASetIndexBuffer {
                        view: md::IndexBufferView {
                            resource: ObjectId::from_raw(2),
                            offset: 0,
                            size: 6,
                            format: 57,
                        },
                    },
                    md::Command::SetStateObject {
                        state_object: Some(state_object),
                    },
                    md::Command::SetProgram {
                        program: md::SetProgram::GenericPipeline {
                            program_identifier: identifier,
                        },
                    },
                    md::Command::IASetPrimitiveTopology { topology: 4 },
                    md::Command::DrawIndexedInstanced {
                        index_count_per_instance: 3,
                        instance_count: 1,
                        start_index_location: 0,
                        base_vertex_location: 0,
                        start_instance_location: 0,
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(1),
            data: vertices,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(2),
            data: indices,
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let geometry = run_command(format!("geometry {quoted_capture} 6"));
    assert_eq!(geometry.code, 0, "{}", geometry.text);
    for expected in [
        "event 6 draw",
        "indices elements=3 instances=1 firstInstance=0 firstElement=0 vertexOffset=0 instance=0 shown=3 skipped=0",
        "column location=0 binding=0 format=R32G32_SFLOAT components=2",
        "2 2 5,6",
        "1 1 3,4",
        "0 0 1,2",
    ] {
        assert!(
            geometry.text.contains(expected),
            "missing {expected:?} in {}",
            geometry.text
        );
    }
    let draw = run_command(format!("draw {quoted_capture} 6"));
    assert_eq!(draw.code, 0, "{}", draw.text);
    assert!(
        draw.text
            .contains("state-object-program program=main topology=0 fill=0 cull=0 depth=0/0/0 blend=0 samples=1x0 rtvs=0 dsv=0x0 inputs=1 sampleMask=0x0"),
        "{}",
        draw.text
    );
}

#[test]
fn direct3d_video_commands_report_events_resources_and_summary() {
    let dir = TempDir::new("video");
    let capture = dir.path().join("video.lcap");
    let resource = |id_raw: u32, name: &str| md::Record::Resource {
        id: ObjectId::from_raw(id_raw),
        created: 1,
        resource: md::ResourceDesc {
            name: name.to_owned(),
            heap: md::HeapType::Default,
            heap_flags: 0,
            alignment: 0,
            flags: 0,
            initial_state: 0,
            initial_layout: None,
            castable_formats: Vec::new(),
            clear: None,
            kind: md::ResourceKind::Buffer { size: 64 },
            placement: md::ResourcePlacement::Committed,
        },
    };
    let stream = md::VideoProcessInputStream {
        texture: Some(ObjectId::from_raw(1)),
        subresource: 0,
        past_frames: Vec::new(),
        future_frames: Vec::new(),
    };
    let lut = md::VideoLutTransform {
        configuration: md::VideoLutTransformConfiguration {
            config_flags: 1,
            upsampled_chroma_input: 0,
            format_1dlut: 10,
            format_3dlut: 10,
            color_space_3dlut_output: 0,
            interpolation_3dlut: 0,
            dimension_3dlut: 1,
        },
        update_flags: 1,
        csc_matrix: [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0],
        ],
        transform_1dlut: Some(ObjectId::from_raw(3)),
        subresource_1dlut: 0,
        input_spacing_1dlut: None,
        subresource_input_spacing_1dlut: 0,
        transform_3dlut: Some(ObjectId::from_raw(3)),
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        resource(1, "input"),
        resource(2, "output"),
        resource(3, "lut"),
        resource(4, "bitstream"),
        md::Record::Video {
            id: ObjectId::from_raw(30),
            object: md::VideoObject::Processor {
                node_mask: 0,
                protected_session: None,
                output: md::VideoProcessOutputStreamDesc::default(),
                inputs: vec![md::VideoProcessInputStreamDesc::default()],
                lut: true,
            },
        },
        md::Record::Video {
            id: ObjectId::from_raw(31),
            object: md::VideoObject::Decoder {
                desc: md::VideoDecoderDesc::default(),
                protected_session: None,
            },
        },
        md::Record::Video {
            id: ObjectId::from_raw(32),
            object: md::VideoObject::DecoderHeap {
                desc: md::VideoDecoderHeapDesc::default(),
                protected_session: None,
            },
        },
        md::Record::Queue {
            id: ObjectId::from_raw(20),
            queue: md::QueueDesc {
                queue_type: 5,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: ObjectId::from_raw(20),
                commands: vec![
                    md::Command::VideoDecodeFrame {
                        decoder: ObjectId::from_raw(31),
                        output: md::VideoDecodeOutputArguments {
                            texture: Some(ObjectId::from_raw(2)),
                            subresource: 0,
                            conversion: md::VideoDecodeConversion::default(),
                            histograms: None,
                        },
                        input: md::VideoDecodeInputArguments {
                            frame_arguments: Vec::new(),
                            reference_frames: vec![md::VideoDecodeReferenceFrame {
                                texture: Some(ObjectId::from_raw(1)),
                                subresource: 0,
                            }],
                            reference_heaps: Some(vec![Some(ObjectId::from_raw(32))]),
                            compressed_bitstream: md::VideoDecodeCompressedBitstream {
                                buffer: Some(ObjectId::from_raw(4)),
                                offset: 0,
                                size: 32,
                            },
                            heap: Some(ObjectId::from_raw(32)),
                        },
                    },
                    md::Command::VideoProcessFrames {
                        processor: ObjectId::from_raw(30),
                        output: md::VideoProcessOutputArguments {
                            streams: [
                                md::VideoProcessSubresource {
                                    texture: Some(ObjectId::from_raw(2)),
                                    subresource: 0,
                                },
                                md::VideoProcessSubresource {
                                    texture: None,
                                    subresource: 0,
                                },
                            ],
                            target_rectangle: md::Rect::default(),
                        },
                        inputs: vec![md::VideoProcessInputArguments {
                            streams: [stream.clone(), stream],
                            transform: md::VideoProcessTransform::default(),
                            flags: 0,
                            rate: md::VideoProcessInputRate::default(),
                            filter_levels: [0; 32],
                            alpha_blending: md::VideoProcessAlphaBlending::default(),
                            field_type: 0,
                            lut: Some(lut),
                        }],
                    },
                ],
            },
        },
        md::Record::FrameEnd(1),
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let events = run_command(format!("events {quoted_capture}"));
    assert_success(
        &events,
        "event 1 video-decode decoder #31 output #2#0 refs 1 heaps 1 arguments 0 histograms 0",
    );
    assert_success(
        &events,
        "event 2 video-process processor #30 inputs 1 output #2#0 lut true field false",
    );
    let used = run_command(format!("resources {quoted_capture} --event 2"));
    assert_success(&used, "resource 1 kind buffer");
    assert_success(&used, "resource 3 kind buffer");
    assert_success(&used, "resources 3");
    let summary = run_command(format!("summary {quoted_capture}"));
    assert_success(&summary, "video 3");
    let validated = run_command(format!("validate {quoted_capture}"));
    assert_success(&validated, "video 3");
}

#[test]
fn direct3d_video_encode_extension_and_cpu_resolve_cli() {
    let dir = TempDir::new("video-encode");
    let capture = dir.path().join("capture.d3d");
    let h264_config = md::VideoEncoderCodecConfiguration::H264 {
        flags: 4,
        direct_mode: 1,
        deblocking_mode: 2,
    };
    let sequence = md::VideoEncoderSequenceControl {
        flags: 0,
        intra_refresh: md::VideoEncoderIntraRefresh {
            mode: 0,
            duration: 0,
        },
        rate_control: md::VideoEncoderRateControl {
            mode: 1,
            flags: 0,
            configuration: Some(md::VideoEncoderRateControlConfig::Cqp(
                md::VideoEncoderCqp {
                    intracoded_qp: 24,
                    prev_ref_qp: 26,
                    bidirectional_ref_qp: 28,
                },
            )),
            target_frame_rate: md::VideoRational {
                numerator: 30,
                denominator: 1,
            },
        },
        resolution: md::VideoEncoderResolution {
            width: 64,
            height: 64,
        },
        layout_mode: 0,
        subregions: md::VideoEncoderSubregionLayout::None,
        gop: md::VideoEncoderGopStructure::H264 {
            gop_length: 1,
            p_picture_period: 1,
            pic_order_cnt_type: 0,
            log2_max_frame_num_minus4: 0,
            log2_max_pic_order_cnt_lsb_minus4: 0,
        },
    };
    let picture_data =
        md::VideoEncoderPictureData::H264(Box::new(md::VideoEncoderH264PictureData {
            flags: 0,
            frame_type: 3,
            pic_parameter_set_id: 0,
            idr_pic_id: 0,
            picture_order_count_number: 0,
            frame_decoding_order_number: 0,
            temporal_layer_index: 0,
            list0_reference_frames: Vec::new(),
            list1_reference_frames: Vec::new(),
            reference_frames: Vec::new(),
            adaptive_ref_pic_marking_mode_flag: 0,
            ref_pic_marking_operations: Vec::new(),
            list0_ref_pic_modifications: Vec::new(),
            list1_ref_pic_modifications: Vec::new(),
            qp_map: Vec::new(),
        }));
    let payload = md::VideoParameterPayload::new(
        vec![0; 16],
        vec![md::VideoParameterReference {
            offset: 0,
            resource: ObjectId::from_raw(2),
        }],
    )
    .unwrap();
    let resource = |raw: u32, size: u64| md::Record::Resource {
        id: ObjectId::from_raw(raw),
        created: 1,
        resource: md::ResourceDesc {
            name: format!("resource-{raw}"),
            heap: md::HeapType::Default,
            heap_flags: 0,
            alignment: 64,
            flags: 0,
            initial_state: 0,
            initial_layout: None,
            castable_formats: Vec::new(),
            clear: None,
            kind: md::ResourceKind::Buffer { size },
            placement: md::ResourcePlacement::Committed,
        },
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        resource(1, 1024),
        resource(2, 1024),
        resource(3, 1024),
        resource(4, 1024),
        resource(5, 4096),
        resource(6, 4096),
        resource(7, 1024),
        resource(8, 1024),
        md::Record::Video {
            id: ObjectId::from_raw(30),
            object: md::VideoObject::Encoder {
                desc: md::VideoEncoderDesc {
                    node_mask: 0,
                    flags: 0,
                    codec: md::VIDEO_ENCODER_CODEC_H264,
                    profile: 0,
                    input_format: 103,
                    configuration: h264_config,
                    max_motion_estimation_precision: 0,
                },
                protected_session: None,
            },
        },
        md::Record::Video {
            id: ObjectId::from_raw(31),
            object: md::VideoObject::EncoderHeap {
                desc: md::VideoEncoderHeapDesc {
                    node_mask: 0,
                    flags: 0,
                    codec: md::VIDEO_ENCODER_CODEC_H264,
                    profile: 0,
                    level: md::VideoEncoderLevel::H264(4),
                    resolutions: vec![md::VideoEncoderResolution {
                        width: 64,
                        height: 64,
                    }],
                    pow2_downscale_factor: None,
                },
                protected_session: None,
            },
        },
        md::Record::Video {
            id: ObjectId::from_raw(32),
            object: md::VideoObject::ExtensionCommand {
                desc: md::VideoExtensionCommandDesc {
                    node_mask: 0,
                    command_id: [3; 16],
                },
                parameters: payload.clone(),
                protected_session: None,
            },
        },
        md::Record::Queue {
            id: ObjectId::from_raw(20),
            queue: md::QueueDesc {
                queue_type: 5,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: ObjectId::from_raw(20),
                commands: vec![
                    md::Command::VideoEncodeFrame {
                        encoder: ObjectId::from_raw(30),
                        heap: ObjectId::from_raw(31),
                        output: md::VideoEncoderOutputArguments {
                            bitstream: md::VideoEncoderFullFrameBitstream {
                                buffer: Some(ObjectId::from_raw(3)),
                                frame_start_offset: 0,
                            },
                            reconstructed_picture: md::VideoEncoderReconstructedPicture {
                                texture: Some(ObjectId::from_raw(4)),
                                subresource: 0,
                            },
                            output_metadata: md::VideoEncoderMetadataBuffer {
                                buffer: Some(ObjectId::from_raw(5)),
                                offset: 0,
                            },
                        },
                        input: md::VideoEncoderInputArguments {
                            sequence,
                            picture: md::VideoEncoderPictureControl {
                                intra_refresh_frame_index: 0,
                                flags: 0,
                                data: picture_data,
                                reference_frames: vec![md::VideoEncoderReferenceFrame {
                                    texture: Some(ObjectId::from_raw(2)),
                                    subresource: 0,
                                }],
                            },
                            input_frame: Some(ObjectId::from_raw(1)),
                            input_subresource: 0,
                            current_frame_bitstream_metadata_size: 64,
                        },
                    },
                    md::Command::VideoResolveEncoderOutputMetadata1 {
                        input: md::VideoEncoderResolveMetadataInput1 {
                            codec: md::VIDEO_ENCODER_CODEC_H264,
                            profile: 0,
                            input_format: 103,
                            resolution: md::VideoEncoderResolution {
                                width: 64,
                                height: 64,
                            },
                            hw_metadata: md::VideoEncoderMetadataBuffer {
                                buffer: Some(ObjectId::from_raw(5)),
                                offset: 0,
                            },
                            optional_metadata: 0,
                            configuration: Some(h264_config),
                        },
                        output: md::VideoEncoderResolveMetadataOutput1 {
                            resolved_layout: md::VideoEncoderMetadataBuffer {
                                buffer: Some(ObjectId::from_raw(6)),
                                offset: 0,
                            },
                            output_qp_map: None,
                            output_satd_map: None,
                            output_bit_allocation_map: None,
                            resolved_frame_psnr: None,
                            resolved_subregions_psnr: None,
                        },
                    },
                    md::Command::VideoResolveEncoderInputParamLayout {
                        input: md::VideoEncoderResolveInputLayoutInput {
                            session: md::VideoEncoderInputMapSessionInfo {
                                codec: md::VIDEO_ENCODER_CODEC_H264,
                                profile: 0,
                                level: md::VideoEncoderLevel::H264(4),
                                input_format: 103,
                                resolution: md::VideoEncoderResolution {
                                    width: 64,
                                    height: 64,
                                },
                                configuration: h264_config,
                                subregion_layout_mode: 0,
                                subregion_layout: md::VideoEncoderSubregionLayout::None,
                            },
                            data: md::VideoEncoderInputMapData::QuantizationMatrix {
                                quantization_map: Some(ObjectId::from_raw(7)),
                            },
                        },
                        output: md::VideoEncoderResolveInputLayoutOutput {
                            layout_buffer: Some(ObjectId::from_raw(8)),
                        },
                    },
                    md::Command::VideoInitializeExtensionCommand {
                        extension_command: ObjectId::from_raw(32),
                        parameters: payload.clone(),
                    },
                    md::Command::VideoExecuteExtensionCommand {
                        extension_command: ObjectId::from_raw(32),
                        parameters: payload.clone(),
                    },
                ],
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::VideoEncoderCpuResolve {
                encoder: ObjectId::from_raw(30),
                input: md::VideoEncoderCpuResolveInput {
                    resolution: md::VideoEncoderResolution {
                        width: 64,
                        height: 64,
                    },
                    hw_metadata: md::VideoEncoderMetadataBuffer {
                        buffer: Some(ObjectId::from_raw(5)),
                        offset: 0,
                    },
                    optional_metadata: 0,
                    configuration: h264_config,
                },
                output: md::VideoEncoderCpuResolveOutput {
                    resolved_layout_metadata: md::VideoEncoderCpuResolveBuffer::new(4, vec![1; 4])
                        .unwrap(),
                    output_qp_map: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new()).unwrap(),
                    output_satd_map: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new()).unwrap(),
                    output_bit_allocation_map: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new())
                        .unwrap(),
                    resolved_frame_psnr_data: md::VideoEncoderCpuResolveBuffer::new(0, Vec::new())
                        .unwrap(),
                    resolved_subregions_psnr_data: md::VideoEncoderCpuResolveBuffer::new(
                        0,
                        Vec::new(),
                    )
                    .unwrap(),
                },
            },
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::VideoDeviceExecuteExtensionCommand {
                extension_command: ObjectId::from_raw(32),
                parameters: payload,
                output: md::VideoParameterPayload::new(
                    vec![0; 8],
                    vec![md::VideoParameterReference {
                        offset: 0,
                        resource: ObjectId::from_raw(3),
                    }],
                )
                .unwrap(),
            },
        },
        md::Record::FrameEnd(1),
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let events = run_command(format!("events {quoted_capture}"));
    assert_success(
        &events,
        "video-encode encoder #30 heap #31 codec h264 64x64 input #1#0 -> bitstream #3@0 metadata #5@0",
    );
    assert_success(
        &events,
        "video-resolve-metadata1 codec h264 64x64 optional 0x0 #5@0 -> #6@0 maps none/none/none psnr false",
    );
    assert_success(
        &events,
        "video-resolve-input-layout codec h264 64x64 map quantization -> #8",
    );
    assert_success(
        &events,
        "video-initialize-extension command #32 bytes 16 refs 1",
    );
    assert_success(
        &events,
        "video-execute-extension command #32 bytes 16 refs 1",
    );
    let used = run_command(format!("resources {quoted_capture} --event 1"));
    assert_success(&used, "resource 1 kind buffer");
    assert_success(&used, "resource 2 kind buffer");
    assert_success(&used, "resources 5");
    let calls = run_command(format!("events {quoted_capture} --calls"));
    assert_success(&calls, "video-encoder-cpu-resolve encoder 30");
    assert_success(
        &calls,
        "video-device-extension command 32 parameters 16 bytes refs 1 output 8 bytes refs 1",
    );
    let submissions = run_command(format!("submissions {quoted_capture}"));
    assert_success(&submissions, "video-encoder-cpu-resolve");
    assert_success(&submissions, "video-device-extension");
    let summary = run_command(format!("summary {quoted_capture}"));
    assert_success(&summary, "video 3");
    let validated = run_command(format!("validate {quoted_capture}"));
    assert_success(&validated, "video 3");
}

#[test]
fn direct3d_fault_reports_dred_breadcrumbs_and_page_faults() {
    let dir = TempDir::new("fault");
    let capture = dir.path().join("capture.lcap");
    write_direct3d_capture(&capture, None);
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!("fault {quoted_capture}"));
    assert_success(&reply, "faults 1");
    assert_success(
        &reply,
        "fault index=0 frame=1 operation=GetDeviceRemovedReason reason=0x887a0005 description=dxgi-error-device-removed deviceState=page-fault breadcrumbs=1 pageFault=true",
    );
    assert_success(
        &reply,
        "fault-breadcrumb fault=0 index=0 commandList=list commandQueue=queue count=2 last=1 operations=3,4",
    );
    assert_success(
        &reply,
        "fault-page-fault fault=0 address=0x1000 flags=0x1 existing=1 recentFreed=0",
    );
    assert_success(
        &reply,
        "fault-allocation fault=0 kind=existing index=0 type=resource name=buffer",
    );
}

#[test]
fn direct3d_draw_reports_graphics_state_root_parameters_and_descriptor_timeline() {
    let dir = TempDir::new("draw-state");
    let capture = dir.path().join("draw-state.lcap");
    let bytecode = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../lampas-shader/tests/fixtures/dxbc_debug_embedded.cso"),
    )
    .unwrap();
    let buffer1 = ObjectId::from_raw(1);
    let buffer2 = ObjectId::from_raw(2);
    let root = ObjectId::from_raw(8);
    let pipeline = ObjectId::from_raw(10);
    let heap = ObjectId::from_raw(30);
    let queue = ObjectId::from_raw(40);
    let mut root_blob = Vec::new();
    for word in [2u32, 1, 24, 0, 0, 0, 0, 5, 36, 1, 44, 2, 1, 0, 0, 0, 0] {
        root_blob.extend_from_slice(&word.to_le_bytes());
    }
    let blend_target = md::RenderTargetBlend {
        blend_enable: true,
        logic_op_enable: false,
        src_blend: 5,
        dest_blend: 6,
        blend_op: 1,
        src_blend_alpha: 5,
        dest_blend_alpha: 6,
        blend_op_alpha: 1,
        logic_op: 0,
        render_target_write_mask: 0xf,
    };
    let stencil_op = md::DepthStencilOp {
        stencil_fail_op: 2,
        stencil_depth_fail_op: 3,
        stencil_pass_op: 4,
        stencil_func: 7,
    };
    let buffer_record = |id, size| md::Record::Resource {
        id,
        created: 1,
        resource: md::ResourceDesc {
            name: "cbuffer".to_owned(),
            heap: md::HeapType::Upload,
            heap_flags: 0,
            alignment: 0,
            flags: 0,
            initial_state: 0,
            initial_layout: None,
            castable_formats: Vec::new(),
            clear: None,
            kind: md::ResourceKind::Buffer { size },
            placement: md::ResourcePlacement::Committed,
        },
    };
    let descriptor = |buffer, offset, size| md::Descriptor::ConstantBufferView {
        buffer: Some(buffer),
        offset,
        size,
    };
    let draw = md::Command::DrawInstanced {
        vertex_count_per_instance: 3,
        instance_count: 1,
        start_vertex_location: 0,
        start_instance_location: 0,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        buffer_record(buffer1, 256),
        buffer_record(buffer2, 256),
        md::Record::RootSignature {
            id: root,
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: root_blob,
                library: None,
            },
        },
        md::Record::Pipeline {
            id: pipeline,
            pipeline: md::PipelineDesc::Graphics(Box::new(md::GraphicsPipeline {
                root_signature: Some(root),
                vs: Vec::new(),
                ps: bytecode,
                ds: Vec::new(),
                hs: Vec::new(),
                gs: Vec::new(),
                stream_output: md::StreamOutput {
                    entries: Vec::new(),
                    buffer_strides: Vec::new(),
                    rasterized_stream: 0,
                },
                blend_state: md::BlendDesc {
                    alpha_to_coverage_enable: true,
                    independent_blend_enable: false,
                    render_targets: [blend_target; 8],
                },
                sample_mask: 0xf0f0f0f0,
                rasterizer_state: md::RasterizerDesc {
                    fill_mode: 2,
                    cull_mode: 3,
                    front_counter_clockwise: true,
                    depth_bias: 7,
                    depth_bias_clamp: 0.5,
                    slope_scaled_depth_bias: 0.25,
                    depth_clip_enable: false,
                    multisample_enable: true,
                    antialiased_line_enable: true,
                    forced_sample_count: 2,
                    conservative_raster: 1,
                },
                depth_stencil_state: md::DepthStencilDesc {
                    depth_enable: true,
                    depth_write_mask: 0,
                    depth_func: 4,
                    stencil_enable: true,
                    stencil_read_mask: 0x3f,
                    stencil_write_mask: 0x0f,
                    front_face: stencil_op,
                    back_face: stencil_op,
                },
                input_layout: vec![md::InputElement {
                    semantic_name: "POSITION".to_owned(),
                    semantic_index: 0,
                    format: 6,
                    input_slot: 0,
                    aligned_byte_offset: 0,
                    input_slot_class: 0,
                    instance_data_step_rate: 0,
                }],
                ib_strip_cut_value: 0,
                primitive_topology_type: 4,
                num_render_targets: 0,
                rtv_formats: [0; 8],
                dsv_format: 0,
                sample_count: 1,
                sample_quality: 0,
                node_mask: 0,
                cached_pso: Vec::new(),
                flags: 0,
            })),
        },
        md::Record::DescriptorHeap {
            id: heap,
            heap: md::DescriptorHeapDesc {
                heap_type: 1,
                num_descriptors: 1,
                flags: 0,
                node_mask: 0,
                gpu_start: 0,
                increment: 0,
            },
        },
        md::Record::Descriptor {
            frame: 1,
            heap,
            index: 0,
            descriptor: descriptor(buffer1, 64, 128),
        },
        md::Record::Queue {
            id: queue,
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue,
                commands: vec![
                    md::Command::SetDescriptorHeaps { heaps: vec![heap] },
                    md::Command::SetPipelineState {
                        pipeline: Some(pipeline),
                    },
                    md::Command::SetGraphicsRootSignature {
                        root_signature: Some(root),
                    },
                    md::Command::SetGraphicsRootDescriptorTable {
                        root_parameter: 0,
                        base: md::DescriptorRef { heap, index: 0 },
                    },
                    md::Command::RSSetViewports {
                        viewports: vec![md::Viewport {
                            top_left_x: 1.0,
                            top_left_y: 2.0,
                            width: 160.0,
                            height: 120.0,
                            min_depth: 0.25,
                            max_depth: 0.75,
                        }],
                    },
                    md::Command::RSSetScissorRects {
                        rects: vec![md::Rect {
                            left: 1,
                            top: 2,
                            right: 101,
                            bottom: 52,
                        }],
                    },
                    md::Command::OMSetBlendFactor {
                        factor: [0.5, 0.25, 0.125, 1.0],
                    },
                    md::Command::OMSetStencilRef { value: 9 },
                    draw.clone(),
                    md::Command::DescriptorWrites {
                        writes: vec![md::DescriptorWrite {
                            reference: md::DescriptorRef { heap, index: 0 },
                            descriptor: Some(descriptor(buffer2, 32, 64)),
                        }],
                    },
                    draw,
                ],
            },
        },
        md::Record::FrameEnd(1),
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let first = run_command(format!("draw {quoted_capture} 9"));
    assert_eq!(first.code, 0, "{}", first.text);
    for expected in [
        "raster polygon=WIREFRAME cull=BACK front=COUNTER_CLOCKWISE bias=7 biasClamp=0.5 slopeBias=0.25 depthClip=0 multisample=1 antialiasedLine=1 forcedSamples=2 conservative=1",
        "blend alphaToCoverage=1 independent=0 sampleMask=0xf0f0f0f0 targets=8",
        "blend-target 0 enabled=1 src=SRC_ALPHA dst=ONE_MINUS_SRC_ALPHA op=ADD srcAlpha=SRC_ALPHA dstAlpha=ONE_MINUS_SRC_ALPHA opAlpha=ADD writeMask=0xf logicOp=off",
        "depth test=1 write=0 cmp=LESS_OR_EQUAL",
        "stencil test=1 read=0x3f write=0xf front=fail:ZERO,pass:INCREMENT_AND_CLAMP,zfail:REPLACE,cmp:GREATER_OR_EQUAL back=fail:ZERO,pass:INCREMENT_AND_CLAMP,zfail:REPLACE,cmp:GREATER_OR_EQUAL",
        "blend-factor 0.5 0.25 0.125 1",
        "topology none vertex-buffers 0 index-buffer none viewports 1 scissors 1 stencil-ref 9",
        "viewport 0 1,2,160,120 depth=0.25,0.75",
        "scissor 0 1,2,100x50",
        "root-parameter 0 visibility=pixel kind=table base=#30:0 ranges=cbv:b0[1]@0",
        "binding stage=ps kind=cbuffer set=0 binding=0 resource=1 offset=64 size=128 name=Frame root=0 descriptor=#30:0",
        "vertexInput 0 binding=0 format=R32G32B32_SFLOAT offset=0 step=0 rate=0 semantic=POSITION0",
    ] {
        assert!(
            first.text.contains(expected),
            "missing {expected:?} in {}",
            first.text
        );
    }
    let second = run_command(format!("draw {quoted_capture} 11"));
    assert_eq!(second.code, 0, "{}", second.text);
    assert!(
        second
            .text
            .contains("binding stage=ps kind=cbuffer set=0 binding=0 resource=2 offset=32 size=64 name=Frame root=0 descriptor=#30:0"),
        "{}",
        second.text
    );

    let draw_json = run_command(format!("draw {quoted_capture} 9 --json"));
    assert_eq!(draw_json.code, 0, "{}", draw_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&draw_json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["event"], 9);
    assert_eq!(parsed["pipeline"], 10);
    assert_eq!(parsed["pipeline_kind"], "pipeline-graphics");
    assert_eq!(parsed["stencil_ref"], 9);
    assert_eq!(parsed["root_parameters"][0]["kind"], "table");
    assert_eq!(parsed["bindings"][0]["kind"], "cbuffer");
    assert_eq!(parsed["bindings"][0]["resource"], 1);
    assert_eq!(parsed["rasterizer"]["fill"], "WIREFRAME");
    assert_eq!(parsed["depth_stencil"]["depth_compare"], "LESS_OR_EQUAL");

    let constants = run_command(format!("constants {quoted_capture} 9 --json"));
    assert_eq!(constants.code, 0, "{}", constants.text);
    let parsed: serde_json::Value = serde_json::from_str(&constants.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["event"], 9);
    assert_eq!(parsed["bindings"][0]["kind"], "constantBuffer");
    assert!(parsed["bindings"][0]["values"].is_array());

    let timing = run_command(format!("timing {quoted_capture} --json"));
    assert_eq!(timing.code, 0, "{}", timing.text);
    let parsed: serde_json::Value = serde_json::from_str(&timing.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["timestamp_frequency"], 0);

    let state_diff = run_command(format!("state-diff {quoted_capture} 9 11"));
    assert_eq!(state_diff.code, 0, "{}", state_diff.text);
    assert!(
        state_diff.text.starts_with(
            "state-diff identical=0 left-frame=1 left-event=9 right-frame=1 right-event=11"
        ),
        "{}",
        state_diff.text
    );
    assert!(
        state_diff.text.contains(
            "difference category=binding field=bindings[ps:cbuffer:0:0].resource left=\"buffer:\\\"cbuffer\\\"#0\" right=\"buffer:\\\"cbuffer\\\"#1\""
        ),
        "{}",
        state_diff.text
    );
    assert!(
        state_diff.text.contains(
            "difference category=binding field=bindings[ps:cbuffer:0:0].offset left=64 right=32"
        ),
        "{}",
        state_diff.text
    );
    let state_diff_json = run_command(format!("state-diff {quoted_capture} 9 11 --json"));
    assert_eq!(state_diff_json.code, 0, "{}", state_diff_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&state_diff_json.text).unwrap();
    assert_eq!(parsed["identical"], false);
    assert_eq!(parsed["left_frame"], 1);
    assert_eq!(parsed["right_frame"], 1);
    assert!(parsed["counts"]["binding"].as_u64().unwrap() >= 2);
    assert_eq!(parsed["counts"]["state"], 0);
    assert!(
        parsed["differences"]
            .as_array()
            .unwrap()
            .iter()
            .any(|difference| {
                difference["category"] == "binding"
                    && difference["field"] == "bindings[ps:cbuffer:0:0].resource"
            })
    );
    let same = run_command(format!(
        "state-diff {quoted_capture} 9 9 --fail-on-difference --right-capture {quoted_capture}"
    ));
    assert_eq!(same.code, 0, "{}", same.text);
    assert!(
        same.text.starts_with("state-diff identical=1"),
        "{}",
        same.text
    );
    let state_only = run_command(format!("state-diff {quoted_capture} 9 11 --category state"));
    assert_eq!(state_only.code, 0, "{}", state_only.text);
    assert!(
        state_only.text.starts_with("state-diff identical=1"),
        "{}",
        state_only.text
    );
    let state_only_failed = run_command(format!(
        "state-diff {quoted_capture} 9 11 --category state --fail-on-difference"
    ));
    assert_eq!(state_only_failed.code, 0, "{}", state_only_failed.text);
    let binding_only = run_command(format!(
        "state-diff {quoted_capture} 9 11 --category binding --json"
    ));
    assert_eq!(binding_only.code, 0, "{}", binding_only.text);
    let parsed: serde_json::Value = serde_json::from_str(&binding_only.text).unwrap();
    assert_eq!(parsed["identical"], false);
    assert_eq!(parsed["counts"]["state"], 0);
    assert_eq!(parsed["counts"]["binding"], 3);
    let bad_category = run_command(format!("state-diff {quoted_capture} 9 11 --category bogus"));
    assert_eq!(bad_category.code, 1, "{}", bad_category.text);
    assert!(
        bad_category.text.contains("unknown state-diff category"),
        "{}",
        bad_category.text
    );
    let differed = run_command(format!(
        "state-diff {quoted_capture} 9 11 --fail-on-difference"
    ));
    assert_eq!(differed.code, 3, "{}", differed.text);
    assert!(
        differed.text.contains("the events differ"),
        "{}",
        differed.text
    );
    let missing = run_command(format!("state-diff {quoted_capture} 9 99"));
    assert_eq!(missing.code, 1, "{}", missing.text);
    assert!(missing.text.contains("has no event 99"), "{}", missing.text);
}

#[test]
fn direct3d_databases_reports_stored_operations_and_rejects_other_apis() {
    let dir = TempDir::new("databases");
    let capture = dir.path().join("databases.lcap");
    let application = md::StateObjectDatabaseApplication {
        executable: "game.exe".to_owned(),
        name: "Game".to_owned(),
        version: 1,
        engine: "Engine".to_owned(),
        engine_version: 2,
        app_id: Some([5; 16]),
    };
    let pipeline = md::PipelineDesc::Stream(Box::new(md::StreamPipeline {
        subobjects: vec![
            md::PipelineSubobject::SerializedRootSignature(vec![1, 2, 3]),
            md::PipelineSubobject::VertexShader(vec![4, 5, 6]),
        ],
    }));
    let stored_state_object = || md::StateObjectDesc {
        object_type: 2,
        roots: vec![0],
        subobjects: vec![md::StateSubobject::ExistingCollectionByKey {
            key: b"collection.key".to_vec(),
            exports: vec![md::ShaderExport {
                name: "VSMain".to_owned(),
                rename: None,
                flags: 0,
            }],
        }],
    };
    let groups = vec![md::StateObjectDatabaseGroup {
        key: b"group.key".to_vec(),
        version: 4,
    }];
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::StateObject {
            id: ObjectId::from_raw(50),
            state_object: md::StateObject {
                base: None,
                desc: md::StateObjectDesc {
                    object_type: 1,
                    roots: Vec::new(),
                    subobjects: Vec::new(),
                },
            },
        },
        md::Record::StateObjectDatabase {
            id: ObjectId::from_raw(60),
            path: "game.sodb".to_owned(),
            desc: md::StateObjectDatabaseDesc {
                flags: 1,
                journal_mode: Some(2),
                busy_timeout_ms: Some(5000),
            },
        },
        md::Record::StateObjectDatabaseOperation {
            database: ObjectId::from_raw(60),
            operation: md::StateObjectDatabaseOperation::SetApplicationDesc { application },
        },
        md::Record::StateObjectDatabaseOperation {
            database: ObjectId::from_raw(60),
            operation: md::StateObjectDatabaseOperation::StorePipelineStateDesc {
                key: b"pso.key".to_vec(),
                version: 1,
                pipeline: pipeline.clone(),
            },
        },
        md::Record::StateObjectDatabaseOperation {
            database: ObjectId::from_raw(60),
            operation: md::StateObjectDatabaseOperation::StorePipelineStateDesc1 {
                groups: groups.clone(),
                pipeline,
            },
        },
        md::Record::StateObjectDatabaseOperation {
            database: ObjectId::from_raw(60),
            operation: md::StateObjectDatabaseOperation::StoreStateObjectDesc {
                key: b"so.key".to_vec(),
                version: 2,
                state_object: stored_state_object(),
                parent_key: Some(b"parent.key".to_vec()),
            },
        },
        md::Record::StateObjectDatabaseOperation {
            database: ObjectId::from_raw(60),
            operation: md::StateObjectDatabaseOperation::StoreStateObjectDesc1 {
                groups,
                state_object: stored_state_object(),
                parent_group_key: Some(b"parent.group".to_vec()),
                created_object: Some(ObjectId::from_raw(50)),
                grow_from_object: None,
            },
        },
        md::Record::StateObjectDatabaseOperation {
            database: ObjectId::from_raw(60),
            operation: md::StateObjectDatabaseOperation::BeginTransaction { kind: 1 },
        },
        md::Record::StateObjectDatabaseOperation {
            database: ObjectId::from_raw(60),
            operation: md::StateObjectDatabaseOperation::CommitTransaction,
        },
        md::Record::StateObjectDatabaseOperation {
            database: ObjectId::from_raw(60),
            operation: md::StateObjectDatabaseOperation::BeginTransaction { kind: 0 },
        },
        md::Record::StateObjectDatabaseOperation {
            database: ObjectId::from_raw(60),
            operation: md::StateObjectDatabaseOperation::RollbackTransaction,
        },
        md::Record::StateObjectDatabaseOperation {
            database: ObjectId::from_raw(60),
            operation: md::StateObjectDatabaseOperation::Checkpoint {
                mode: 1,
                journal_mode: 2,
                previous_journal_mode: Some(0),
            },
        },
        md::Record::StateObjectDatabaseCapture(md::StateObjectDatabaseCapture {
            enabled: true,
            path: Some("capture.sodb".to_owned()),
        }),
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!("databases {quoted_capture}"));
    assert_eq!(reply.code, 0, "{}", reply.text);
    for expected in [
        "databases 1",
        "database-capture enabled=1 path=capture.sodb",
        "database 60 path=game.sodb flags=0x1 journalMode=2 busyTimeoutMs=5000 operations=10",
        "operation database=60 index=0 kind=set-application executable=game.exe name=Game version=1 engine=Engine engineVersion=2 appId=0x05050505050505050505050505050505",
        "operation database=60 index=1 kind=store-pipeline key=pso.key version=1 pipeline=stream(subobjects=2)",
        "operation database=60 index=2 kind=store-pipeline-groups groups=group.key@4 pipeline=stream(subobjects=2)",
        "operation database=60 index=3 kind=store-state-object key=so.key version=2 parent=parent.key stateObject=type=2 roots=1 subobjects=1 libraries=0 exports=0 hitGroups=0 workGraphs=0 programs=0",
        "operation database=60 index=4 kind=store-state-object-groups groups=group.key@4 parentGroup=parent.group created=50 growFrom=- stateObject=type=2 roots=1 subobjects=1 libraries=0 exports=0 hitGroups=0 workGraphs=0 programs=0",
        "operation database=60 index=5 kind=begin-transaction type=1",
        "operation database=60 index=6 kind=commit-transaction",
        "operation database=60 index=7 kind=begin-transaction type=0",
        "operation database=60 index=8 kind=rollback-transaction",
        "operation database=60 index=9 kind=checkpoint mode=1 journalMode=2 previousJournalMode=0",
    ] {
        assert!(
            reply.text.contains(expected),
            "missing {expected:?} in {}",
            reply.text
        );
    }
    let json = run_command(format!("databases {quoted_capture} --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["capture"]["enabled"], true);
    assert_eq!(parsed["capture"]["path"], "capture.sodb");
    assert_eq!(parsed["databases"][0]["id"], 60);
    assert_eq!(parsed["databases"][0]["path"], "game.sodb");
    assert_eq!(parsed["databases"][0]["flags"], 1);
    assert_eq!(parsed["databases"][0]["journal_mode"], 2);
    assert_eq!(parsed["databases"][0]["busy_timeout_ms"], 5000);
    let operations = parsed["databases"][0]["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 10);
    assert_eq!(operations[0]["kind"], "set-application");
    assert_eq!(operations[0]["application"]["name"], "Game");
    assert_eq!(
        operations[0]["application"]["app_id"],
        "0x05050505050505050505050505050505"
    );
    assert_eq!(operations[1]["kind"], "store-pipeline");
    assert_eq!(operations[1]["key"], "pso.key");
    assert_eq!(operations[1]["pipeline"]["kind"], "stream");
    assert_eq!(operations[2]["groups"][0]["key"], "group.key");
    assert_eq!(operations[2]["groups"][0]["version"], 4);
    assert_eq!(operations[3]["parent"], "parent.key");
    assert_eq!(operations[3]["state_object"]["object_type"], 2);
    assert_eq!(operations[4]["parent_group"], "parent.group");
    assert_eq!(operations[4]["created"], 50);
    assert!(operations[4]["grow_from"].is_null());
    assert_eq!(operations[5]["transaction_type"], 1);
    assert_eq!(operations[8]["kind"], "rollback-transaction");
    assert_eq!(operations[9]["mode"], 1);
    assert_eq!(operations[9]["previous_journal_mode"], 0);
    let vulkan = dir.path().join("vulkan.lcap");
    write_vulkan_capture(&vulkan);
    let reply = run_command(format!("databases {}", quoted(&vulkan)));
    assert_failure(&reply, "databases is not supported for Vulkan captures");
}

#[test]
fn direct3d_texel_decodes_points_regions_and_depth_slices() {
    let dir = TempDir::new("texel");
    let capture = dir.path().join("texel.lcap");
    let texture = ObjectId::from_raw(3);
    let volume = ObjectId::from_raw(4);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md::Record::Resource {
            id: texture,
            created: 1,
            resource: md::ResourceDesc {
                name: "swatch".to_owned(),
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
                    width: 2,
                    height: 2,
                    depth_or_array_size: 1,
                    mip_levels: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    layout: 0,
                    layout_guid: None,
                    sampler_feedback_mip_region: [1, 1, 1],
                }),
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::Resource {
            id: volume,
            created: 1,
            resource: md::ResourceDesc {
                name: "volume".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md::ResourceKind::Texture(md::TextureDesc {
                    dimension: md::TextureDimension::Texture3D,
                    width: 1,
                    height: 1,
                    depth_or_array_size: 2,
                    mip_levels: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    layout: 0,
                    layout_guid: None,
                    sampler_feedback_mip_region: [1, 1, 1],
                }),
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Queue {
            id: ObjectId::from_raw(10),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: ObjectId::from_raw(10),
                commands: Vec::new(),
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: texture,
            data: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: volume,
            data: vec![10, 20, 30, 40, 50, 60, 70, 80],
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let path = quoted(&capture);

    let point = run_command(format!("texel {path} --resource 3 --x 1 --y 1 --json"));
    assert_eq!(point.code, 0, "{}", point.text);
    let parsed: serde_json::Value = serde_json::from_str(&point.text).unwrap();
    assert_eq!(parsed["resource"], 3);
    assert_eq!(parsed["kind"], "texture2d");
    assert_eq!(parsed["name"], "swatch");
    assert_eq!(parsed["format"], "VK_FORMAT_R8G8B8A8_UNORM");
    assert_eq!(parsed["samples"][0]["x"], 1);
    assert_eq!(parsed["samples"][0]["y"], 1);
    assert_eq!(parsed["samples"][0]["bytes"], "0d0e0f10");
    assert!((parsed["samples"][0]["value"][0].as_f64().unwrap() - 13.0 / 255.0).abs() < 1e-5);

    let region = run_command(format!("texel {path} --resource 3 --region 0 1 2 1"));
    assert_eq!(region.code, 0, "{}", region.text);
    assert!(
        region
            .text
            .contains("sample x=0 y=1 channels=4 value=(0.04,0.04,0.04,0.05) bytes=090a0b0c"),
        "{}",
        region.text
    );
    assert!(
        region
            .text
            .contains("sample x=1 y=1 channels=4 value=(0.05,0.05,0.06,0.06) bytes=0d0e0f10"),
        "{}",
        region.text
    );

    let slice = run_command(format!(
        "texel {path} --resource 4 --x 0 --y 0 --slice 1 --json"
    ));
    assert_eq!(slice.code, 0, "{}", slice.text);
    let parsed: serde_json::Value = serde_json::from_str(&slice.text).unwrap();
    assert_eq!(parsed["kind"], "texture3d");
    assert_eq!(parsed["extent"], serde_json::json!([1, 1, 1]));
    assert_eq!(parsed["selection"]["depth_slice"], 1);
    assert_eq!(parsed["samples"][0]["bytes"], "323c4650");

    let bad_slice = run_command(format!("texel {path} --resource 4 --x 0 --y 0 --slice 2"));
    assert_eq!(bad_slice.code, 1, "{}", bad_slice.text);
    assert!(
        bad_slice.text.contains("depth slice 2 is outside depth 2"),
        "{}",
        bad_slice.text
    );
}

fn write_direct3d_texture_capture(path: &Path, format: u32, data: &[u8]) {
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md::Record::Queue {
            id: ObjectId::from_raw(10),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::Resource {
            id: ObjectId::from_raw(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "texture".to_owned(),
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
                    width: 2,
                    height: 2,
                    depth_or_array_size: 1,
                    mip_levels: 1,
                    format,
                    sample_count: 1,
                    sample_quality: 0,
                    layout: 0,
                    layout_guid: None,
                    sampler_feedback_mip_region: [0, 0, 0],
                }),
                placement: md::ResourcePlacement::Committed,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: ObjectId::from_raw(10),
                commands: Vec::new(),
            },
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: ObjectId::from_raw(1),
            data: data.to_vec(),
        },
    ];
    direct3d_file::write(path, &records).unwrap();
}

#[test]
fn direct3d_diff_reports_image_metrics_and_slicing_diagnostics() {
    let directory = TempDir::new("diff-image");
    let left = directory.path().join("left.lcap");
    let right = directory.path().join("right.lcap");
    let format = lampas_image::PixelFormat::R8G8B8A8Unorm
        .dxgi_code()
        .unwrap();
    let left_data = [
        10u8, 20, 30, 255, 40, 50, 60, 255, 0, 0, 0, 255, 0, 0, 0, 255,
    ];
    let right_data = [
        11u8, 20, 30, 255, 40, 50, 60, 255, 0, 0, 0, 255, 0, 0, 0, 255,
    ];
    write_direct3d_texture_capture(&left, format, &left_data);
    write_direct3d_texture_capture(&right, format, &right_data);
    let quoted_left = quoted(&left);
    let quoted_right = quoted(&right);
    let json = run_command(format!(
        "diff {quoted_left} {quoted_right} --content --json"
    ));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["content_count"], 1, "{}", json.text);
    let divergence = &parsed["content_divergences"][0];
    assert_eq!(divergence["slot"], "color mip=0 layer=0 sample=0");
    assert_eq!(divergence["image"]["aspect"], "color");
    assert_eq!(divergence["image"]["extent"], serde_json::json!([2, 2, 1]));
    assert_eq!(divergence["image"]["pixels"], 4);
    assert_eq!(divergence["image"]["differing_pixels"], 1);
    assert_eq!(
        divergence["image"]["channel_differences"][0]["differing"],
        1
    );
    let tolerant = run_command(format!(
        "diff {quoted_left} {quoted_right} --content --image-tolerance 0.005 --json"
    ));
    assert_eq!(tolerant.code, 0, "{}", tolerant.text);
    let parsed: serde_json::Value = serde_json::from_str(&tolerant.text).unwrap();
    assert_eq!(parsed["identical"], true, "{}", tolerant.text);
    assert_eq!(parsed["content_count"], 0, "{}", tolerant.text);

    let unsliced_left = directory.path().join("unsliced-left.lcap");
    let unsliced_right = directory.path().join("unsliced-right.lcap");
    write_direct3d_texture_capture(&unsliced_left, 999, &[1, 2, 3, 4]);
    write_direct3d_texture_capture(&unsliced_right, 999, &[1, 2, 3, 5]);
    let unsliced = run_command(format!(
        "diff {} {} --content --json",
        quoted(&unsliced_left),
        quoted(&unsliced_right)
    ));
    assert_eq!(unsliced.code, 0, "{}", unsliced.text);
    let parsed: serde_json::Value = serde_json::from_str(&unsliced.text).unwrap();
    let divergence = &parsed["content_divergences"][0];
    assert_eq!(divergence["slot"], "resource", "{}", unsliced.text);
    assert!(
        divergence["image_error"].as_str().unwrap().contains(
            "content slicing failed: Direct3D 12 texture format 0x3e7 has no pixel decoder"
        ),
        "{}",
        unsliced.text
    );
}
