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
    let upload = ObjectId::from_raw(1);
    let output = ObjectId::from_raw(2);
    let mut records = vec![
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
            resource: md::ResourceDesc {
                name: "upload".to_owned(),
                heap: md::HeapType::Upload,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                clear: None,
                kind: md::ResourceKind::Buffer { size: 64 },
            },
        },
        md::Record::Resource {
            id: output,
            resource: md::ResourceDesc {
                name: "output".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                clear: None,
                kind: md::ResourceKind::Buffer { size: 64 },
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission {
                queue: 0,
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
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: upload,
            data: vec![7; 64],
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: output,
            data: vec![7; 64],
        },
        md::Record::Warning("note".to_owned()),
    ];
    if let Some(reason) = blocker {
        records.push(md::Record::Blocker(reason.to_owned()));
    }
    direct3d_file::write(path, &records).unwrap();
}

fn write_vulkan_capture(path: &Path) {
    let target = SpoolTarget::beside(path);
    let objects = ChunkSpool::new(&target);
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
        format!("resources {quoted_capture} --used-by 1"),
        format!("resources {quoted_capture} --used-by 2"),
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
        "resource 1 kind buffer size 64B heap upload state 0x0",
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
    assert_success(&replies[8], "event 1 barrier 2 0x0 -> 0x8");
    assert_success(&replies[8], "event 2 copy 1@0 -> 2@0 bytes 64");
    assert_success(&replies[8], "events 2");
    assert_success(&replies[9], "events 0");
    assert!(!replies[9].text.contains("event 1"), "{}", replies[9].text);
    assert_success(&replies[10], "event 1 barrier 2 0x0 -> 0x8");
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
        "content {quoted_capture} --id 1 --stage start --out {}",
        quoted(&out)
    ));
    assert_success(&reply, "64B buffer");
    assert_eq!(std::fs::read(&out).unwrap(), vec![7; 64]);
    let reply = run_command(format!(
        "content {quoted_capture} --id 1 --stage start --out {}",
        quoted(&out)
    ));
    assert_failure(&reply, "exists:");
    std::fs::write(&out, b"old").unwrap();
    let reply = run_command(format!(
        "content {quoted_capture} --id 1 --stage start --out {} --force",
        quoted(&out)
    ));
    assert_success(&reply, "64B buffer");
    assert_eq!(std::fs::read(&out).unwrap(), vec![7; 64]);
    let reply = run_command(format!(
        "content {quoted_capture} --id 2 --dir {}",
        quoted(&directory)
    ));
    assert_success(&reply, "files=1 size=64B");
    assert_eq!(
        std::fs::read(directory.join("2-buffer.raw")).unwrap(),
        vec![7; 64]
    );
    let missing_out = dir.path().join("missing.raw");
    let reply = run_command(format!("content {quoted_capture} --id 2"));
    assert_failure(&reply, "content needs --out or --dir");
    let reply = run_command(format!(
        "content {quoted_capture} --out {}",
        quoted(&missing_out)
    ));
    assert_failure(&reply, "has no presented image");
    let reply = run_command(format!(
        "content {quoted_capture} --id 1 --stage end --out {}",
        quoted(&missing_out)
    ));
    assert_failure(&reply, "resource 1 has no end content");
    let rejections = [
        format!(
            "content {quoted_capture} --id 1 --mip 1 --out {}",
            quoted(&missing_out)
        ),
        format!(
            "content {quoted_capture} --id 1 --layer 1 --out {}",
            quoted(&missing_out)
        ),
        format!(
            "content {quoted_capture} --id 1 --sample 1 --out {}",
            quoted(&missing_out)
        ),
        format!(
            "content {quoted_capture} --id 1 --slice 0 --dir {}",
            quoted(&directory)
        ),
        format!(
            "content {quoted_capture} --id 1 --aspect color --out {}",
            quoted(&missing_out)
        ),
    ];
    for line in rejections {
        let reply = run_command(line);
        assert_failure(
            &reply,
            "Direct3D 12 captures only hold whole resource contents",
        );
    }
    let reply = run_command(format!(
        "content {quoted_capture} --id 1 --frame 9 --out {}",
        quoted(&missing_out)
    ));
    assert_failure(&reply, "direct3d capture frame 9 is missing");
}

#[test]
fn direct3d_replay_rejects_unsupported_options_and_delegates_to_replay() {
    let dir = TempDir::new("replay");
    let capture = dir.path().join("capture.lcap");
    write_direct3d_capture(&capture, None);
    let blocked = dir.path().join("blocked.lcap");
    write_direct3d_capture(&blocked, Some("gpu unsupported"));
    let quoted_capture = quoted(&capture);
    let out = dir.path().join("replay.png");
    for option in [
        "--validate".to_owned(),
        format!("--out {}", quoted(&out)),
        "--event 1".to_owned(),
        "--image 1".to_owned(),
    ] {
        let reply = run_command(format!("replay {quoted_capture} {option}"));
        assert_failure(
            &reply,
            "Direct3D 12 replay supports only --frame and --skip-compare in this slice",
        );
    }
    let reply = run_command(format!("replay {quoted_capture} --frame 9 --skip-compare"));
    assert_failure(&reply, "direct3d capture frame 9 is missing");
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
    let lines = [
        ("calls", format!("calls {quoted_capture}")),
        ("draw", format!("draw {quoted_capture} 1")),
        ("usage", format!("usage {quoted_capture} 1")),
        ("profile", format!("profile {quoted_capture}")),
        ("geometry", format!("geometry {quoted_capture} 1")),
        ("history", format!("history {quoted_capture}")),
        ("shaders", format!("shaders {quoted_capture}")),
        ("pipelines", format!("pipelines {quoted_capture}")),
        ("submissions", format!("submissions {quoted_capture}")),
        ("timing", format!("timing {quoted_capture}")),
        (
            "minimize",
            format!(
                "minimize {quoted_capture} --out {}",
                quoted(&dir.path().join("small.lcap"))
            ),
        ),
        ("diff", format!("diff {quoted_capture} {quoted_capture}")),
    ];
    for (command, line) in lines {
        let reply = run_command(line);
        assert_failure(
            &reply,
            &format!("Direct3D 12 captures do not support {command} yet"),
        );
    }
    let reply = run_command(format!(
        "screenshot {quoted_capture} --out {}",
        quoted(&out)
    ));
    assert_failure(&reply, "has no presented image");
    let quoted_vulkan = quoted(&vulkan);
    for (line, expected) in [
        (format!("summary {quoted_vulkan}"), "api Vulkan"),
        (format!("resources {quoted_vulkan}"), "resources 0"),
        (format!("events {quoted_vulkan}"), "events 0"),
        (format!("calls {quoted_vulkan}"), "calls 0"),
        (format!("validate {quoted_vulkan}"), "api Vulkan"),
    ] {
        let reply = run_command(line);
        assert_success(&reply, expected);
        assert!(!reply.text.contains("Direct3D"), "{}", reply.text);
    }
    let reply = run_command(format!(
        "content {quoted_vulkan} --id 1 --out {}",
        quoted(&out)
    ));
    assert_failure(&reply, "has no resource 1");
    assert!(!reply.text.contains("Direct3D"), "{}", reply.text);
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
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Resource {
            id: texture,
            resource: md::ResourceDesc {
                name: "target".to_owned(),
                heap: md::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 1,
                initial_state: 4,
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
                }),
            },
        },
        md::Record::RootSignature {
            id: root,
            root_signature: md::RootSignature {
                node_mask: 0,
                blob: vec![1, 2, 3],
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
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission {
                queue: 0,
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
    assert_success(&reply, "resources 1");
    let reply = run_command(format!("resources {quoted_capture} --kind buffer"));
    assert_success(&reply, "resources 0");
    let reply = run_command(format!("events {quoted_capture} --draws"));
    assert_success(&reply, "event 7 draw vertices 3");
    assert_success(&reply, "event 8 dispatch 1 1 1");
    assert_success(&reply, "events 2");
    let reply = run_command(format!("events {quoted_capture}"));
    assert_success(&reply, "event 1 heaps 30");
    assert_success(&reply, "event 5 render-targets 30:0 depth none");
    assert_success(&reply, "event 6 clear-render-target 30:0");
    let reply = run_command(format!("validate {quoted_capture}"));
    assert_success(&reply, "rootSignatures 1");
    assert_success(&reply, "pipelines 1");
    assert_success(&reply, "descriptorHeaps 1");
    assert_success(&reply, "descriptors 1");
    let out = dir.path().join("texture.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --id 3 --stage end --out {}",
        quoted(&out)
    ));
    assert_success(&reply, "16B texture2d");
    assert_eq!(std::fs::read(&out).unwrap(), vec![1; 16]);
}
