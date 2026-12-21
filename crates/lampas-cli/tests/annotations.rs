use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, run_session};
use lampas_core::ObjectId;
use lampas_direct3d::d3d11;
use lampas_format::{Category, SectionKind, chunk_id};
use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-annotations-{name}-{}-{sequence}",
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

fn frame_records(frames: &[(u32, u8)]) -> Vec<md::Record> {
    let mut records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 4,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
    ];
    for (frame, fill) in frames {
        records.push(md::Record::FrameBegin(*frame));
        records.push(md::Record::Commands {
            frame: *frame,
            commands: vec![md::Command::Draw {
                vertex_count: u32::from(*fill),
                start_vertex: 0,
            }],
        });
        records.push(md::Record::FrameEnd(*frame));
        records.push(md::Record::Content {
            frame: *frame,
            stage: ContentStage::End,
            resource: id(1),
            data: vec![*fill; 4],
        });
    }
    records
}

fn write_capture(path: &Path) {
    d3d11::write(path, &frame_records(&[(1, 3)])).unwrap();
}

#[test]
fn annotations_persist_renames_and_invalidate_the_session_cache() {
    let dir = TempDir::new("persist");
    let capture = dir.path().join("capture.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let lines = vec![
        format!("annotate {quoted_capture} --event 1 --bookmark --note \"first draw\""),
        format!("annotations {quoted_capture}"),
        format!("annotate {quoted_capture} --resource 1 --rename \"main output\""),
        format!("annotations {quoted_capture}"),
        format!("resources {quoted_capture}"),
        format!("annotate {quoted_capture} --event 1 --clear"),
        format!("annotations {quoted_capture}"),
    ];
    let replies = run_lines(&lines);
    assert_eq!(replies[0].code, 0, "{}", replies[0].text);
    assert!(
        replies[0].text.contains("target event:1:1"),
        "{}",
        replies[0].text
    );
    assert!(
        replies[1].text.contains("event:1:1 1 \"first draw\""),
        "{}",
        replies[1].text
    );
    assert!(
        replies[1].text.contains("annotations 1 renames 0"),
        "{}",
        replies[1].text
    );
    assert_eq!(replies[2].code, 0, "{}", replies[2].text);
    assert!(
        replies[3].text.contains("rename object:1 \"main output\""),
        "{}",
        replies[3].text
    );
    assert!(
        replies[3].text.contains("event:1:1 1 \"first draw\""),
        "{}",
        replies[3].text
    );
    assert!(
        replies[3].text.contains("annotations 1 renames 1"),
        "{}",
        replies[3].text
    );
    assert!(
        replies[4].text.contains("name \"main output\""),
        "{}",
        replies[4].text
    );
    assert_eq!(replies[5].code, 0, "{}", replies[5].text);
    assert!(
        replies[6].text.contains("annotations 0 renames 1"),
        "{}",
        replies[6].text
    );

    lampas_format::append_record(
        &capture,
        SectionKind::Objects,
        chunk_id(b"FUTR"),
        Category::Metadata,
        b"future chunk",
    )
    .unwrap();
    let summary = run_command(format!("summary {quoted_capture}"));
    assert_eq!(summary.code, 0, "{}", summary.text);
    assert!(
        summary.text.contains("skipped unknown chunk FUTR"),
        "{}",
        summary.text
    );
    let validate = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validate.code, 0, "{}", validate.text);
    assert!(
        validate.text.contains("skipped unknown chunk FUTR"),
        "{}",
        validate.text
    );
    let annotations = run_command(format!("annotations {quoted_capture}"));
    assert_eq!(annotations.code, 0, "{}", annotations.text);
    assert!(
        annotations.text.contains("rename object:1 \"main output\""),
        "{}",
        annotations.text
    );

    let missing = run_command(format!("annotate {quoted_capture} --event 9 --note x"));
    assert_eq!(missing.code, 1, "{}", missing.text);
    assert!(missing.text.contains("has no event 9"), "{}", missing.text);
    let missing_resource = run_command(format!(
        "annotate {quoted_capture} --resource 99 --rename name"
    ));
    assert_eq!(missing_resource.code, 1, "{}", missing_resource.text);
    assert!(
        missing_resource.text.contains("has no resource 99"),
        "{}",
        missing_resource.text
    );
}

#[test]
fn annotations_json_exposes_entries_and_renames() {
    let dir = TempDir::new("json");
    let capture = dir.path().join("capture.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let replies = run_lines(&[
        format!("annotate {quoted_capture} --event 1 --bookmark --note \"first draw\" --json"),
        format!("annotate {quoted_capture} --resource 1 --rename \"main output\""),
        format!("annotations {quoted_capture} --json"),
    ]);
    assert_eq!(replies[0].code, 0, "{}", replies[0].text);
    let added: serde_json::Value = serde_json::from_str(&replies[0].text).unwrap();
    assert_eq!(added["target"], "event:1:1");
    assert_eq!(added["bookmark"], true);
    assert_eq!(added["note"], "first draw");
    assert_eq!(replies[1].code, 0, "{}", replies[1].text);
    assert_eq!(replies[2].code, 0, "{}", replies[2].text);
    let parsed: serde_json::Value = serde_json::from_str(&replies[2].text).unwrap();
    assert_eq!(parsed["count"], 1);
    assert_eq!(parsed["rename_count"], 1);
    assert_eq!(parsed["entries"][0]["target"], "event:1:1");
    assert_eq!(parsed["entries"][0]["bookmark"], true);
    assert_eq!(parsed["entries"][0]["note"], "first draw");
    assert_eq!(parsed["renames"][0]["object"], 1);
    assert_eq!(parsed["renames"][0]["name"], "main output");
}

fn write_vulkan_minimal(path: &Path) {
    let target = lampas_format::SpoolTarget::beside(path);
    let mut objects = lampas_format::ChunkSpool::new(&target);
    let environment =
        lampas_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            Category::Metadata,
            &environment.encode().unwrap(),
        )
        .unwrap();
    let contents = lampas_format::ChunkSpool::new(&target);
    let recordings = lampas_format::ChunkSpool::new(&target);
    let mut frames = lampas_format::ChunkSpool::new(&target);
    frames
        .push(
            lampas_format::ids::FRAME_BEGIN,
            Category::Metadata,
            &lampas_model::Record::FrameBegin(1).encode().unwrap(),
        )
        .unwrap();
    frames
        .push(
            lampas_format::ids::FRAME_END,
            Category::Metadata,
            &lampas_model::Record::FrameEnd(1).encode().unwrap(),
        )
        .unwrap();
    lampas_format::write(
        path,
        lampas_core::GraphicsApi::Vulkan,
        &[
            lampas_format::Section {
                kind: SectionKind::Objects,
                spool: &objects,
            },
            lampas_format::Section {
                kind: SectionKind::Contents,
                spool: &contents,
            },
            lampas_format::Section {
                kind: SectionKind::Recordings,
                spool: &recordings,
            },
            lampas_format::Section {
                kind: SectionKind::Frames,
                spool: &frames,
            },
        ],
    )
    .unwrap();
}

#[test]
fn unknown_chunks_are_skipped_with_warnings_by_other_backends() {
    let dir = TempDir::new("unknown");
    let direct3d = dir.path().join("direct3d.lcap");
    let queue = ObjectId::from_raw(20);
    lampas_direct3d::file::write(
        &direct3d,
        &[
            lampas_model::direct3d::Record::CaptureEnvironment(
                lampas_core::CaptureEnvironment::current(),
            ),
            lampas_model::direct3d::Record::Queue {
                id: queue,
                queue: lampas_model::direct3d::QueueDesc {
                    queue_type: 0,
                    priority: 0,
                    flags: 0,
                    node_mask: 0,
                },
                timestamp_frequency: 1,
            },
            lampas_model::direct3d::Record::FrameBegin(1),
            lampas_model::direct3d::Record::Submission {
                frame: 1,
                submission: lampas_model::direct3d::Submission::Execute {
                    queue,
                    commands: Vec::new(),
                },
            },
            lampas_model::direct3d::Record::FrameEnd(1),
        ],
    )
    .unwrap();
    let metal = dir.path().join("metal.lcap");
    lampas_metal::file::write(
        &metal,
        &[
            lampas_model::metal::Record::CaptureEnvironment(
                lampas_core::CaptureEnvironment::current(),
            ),
            lampas_model::metal::Record::FrameBegin(1),
            lampas_model::metal::Record::Commands {
                frame: 1,
                commands: Vec::new(),
            },
            lampas_model::metal::Record::FrameEnd(1),
        ],
    )
    .unwrap();
    let vulkan = dir.path().join("vulkan.lcap");
    write_vulkan_minimal(&vulkan);
    for (path, api, capture) in [
        (&direct3d, "direct3d", direct3d.clone()),
        (&metal, "metal", metal.clone()),
        (&vulkan, "vulkan", vulkan.clone()),
    ] {
        lampas_format::append_record(
            path,
            SectionKind::Objects,
            chunk_id(b"FUTR"),
            Category::Metadata,
            b"future chunk",
        )
        .unwrap();
        let reply = run_command(format!("validate {}", quoted(&capture)));
        assert_eq!(reply.code, 0, "{api}: {}", reply.text);
        assert!(
            reply.text.contains("skipped unknown chunk FUTR"),
            "{api}: {}",
            reply.text
        );
    }
}

#[test]
fn annotation_records_apply_in_direct3d12_metal_and_vulkan_captures() {
    let dir = TempDir::new("backends");
    let record = lampas_model::AnnotationRecord::Rename {
        object: id(1),
        name: "renamed".to_owned(),
    };
    let payload = record.encode().unwrap();
    let direct3d = dir.path().join("direct3d.lcap");
    let queue = ObjectId::from_raw(20);
    lampas_direct3d::file::write(
        &direct3d,
        &[
            lampas_model::direct3d::Record::CaptureEnvironment(
                lampas_core::CaptureEnvironment::current(),
            ),
            lampas_model::direct3d::Record::Resource {
                id: id(1),
                created: 1,
                resource: lampas_model::direct3d::ResourceDesc {
                    name: "old".to_owned(),
                    heap: lampas_model::direct3d::HeapType::Default,
                    heap_flags: 0,
                    alignment: 0,
                    flags: 0,
                    initial_state: 0,
                    initial_layout: None,
                    castable_formats: Vec::new(),
                    clear: None,
                    kind: lampas_model::direct3d::ResourceKind::Buffer { size: 4 },
                    placement: lampas_model::direct3d::ResourcePlacement::Committed,
                },
            },
            lampas_model::direct3d::Record::Queue {
                id: queue,
                queue: lampas_model::direct3d::QueueDesc {
                    queue_type: 0,
                    priority: 0,
                    flags: 0,
                    node_mask: 0,
                },
                timestamp_frequency: 1,
            },
            lampas_model::direct3d::Record::FrameBegin(1),
            lampas_model::direct3d::Record::Submission {
                frame: 1,
                submission: lampas_model::direct3d::Submission::Execute {
                    queue,
                    commands: Vec::new(),
                },
            },
            lampas_model::direct3d::Record::FrameEnd(1),
        ],
    )
    .unwrap();
    let metal = dir.path().join("metal.lcap");
    lampas_metal::file::write(
        &metal,
        &[
            lampas_model::metal::Record::CaptureEnvironment(
                lampas_core::CaptureEnvironment::current(),
            ),
            lampas_model::metal::Record::Resource {
                id: id(1),
                created: 1,
                resource: lampas_model::metal::ResourceDesc {
                    name: "old".to_owned(),
                    kind: lampas_model::metal::ResourceKind::Buffer(
                        lampas_model::metal::BufferDesc {
                            length: 4,
                            options: 0,
                        },
                    ),
                },
            },
            lampas_model::metal::Record::FrameBegin(1),
            lampas_model::metal::Record::Commands {
                frame: 1,
                commands: Vec::new(),
            },
            lampas_model::metal::Record::FrameEnd(1),
        ],
    )
    .unwrap();
    let vulkan = dir.path().join("vulkan.lcap");
    write_vulkan_minimal(&vulkan);
    for path in [&direct3d, &metal, &vulkan] {
        lampas_format::append_record(
            path,
            SectionKind::Objects,
            lampas_format::ids::ANNOTATION,
            Category::Metadata,
            &payload,
        )
        .unwrap();
    }
    let d3d =
        lampas_direct3d::file::Capture::load(&direct3d, lampas_format::Verification::Complete)
            .unwrap();
    assert_eq!(d3d.resources[&id(1)].name, "renamed");
    assert_eq!(d3d.resources[&id(1)].resource.name, "renamed");
    assert_eq!(d3d.annotations.renames()[&id(1)], "renamed");
    let metal =
        lampas_metal::file::Capture::load(&metal, lampas_format::Verification::Complete).unwrap();
    assert_eq!(metal.resources[&id(1)].resource.name, "renamed");
    assert_eq!(metal.annotations.renames()[&id(1)], "renamed");
    let vulkan = lampas_frame::Capture::load_verified(&vulkan).unwrap();
    assert_eq!(vulkan.annotations.renames()[&id(1)], "renamed");
}

#[test]
fn diff_supports_distinct_left_and_right_frames() {
    let dir = TempDir::new("diff");
    let capture = dir.path().join("capture.lcap");
    d3d11::write(&capture, &frame_records(&[(1, 1), (2, 2)])).unwrap();
    let quoted_capture = quoted(&capture);
    let same = run_command(format!("diff {quoted_capture} {quoted_capture} --frame 2"));
    assert_eq!(same.code, 0, "{}", same.text);
    assert!(same.text.contains("leftFrame 2"), "{}", same.text);
    assert!(same.text.contains("rightFrame 2"), "{}", same.text);
    assert!(same.text.contains("identical 1"), "{}", same.text);
    let cross = run_command(format!(
        "diff {quoted_capture} {quoted_capture} --left-frame 1 --right-frame 2 --content"
    ));
    assert_eq!(cross.code, 0, "{}", cross.text);
    assert!(cross.text.contains("leftFrame 1"), "{}", cross.text);
    assert!(cross.text.contains("rightFrame 2"), "{}", cross.text);
    assert!(cross.text.contains("identical 0"), "{}", cross.text);
    assert!(
        cross.text.contains("firstByte=0 left=0x01 right=0x02"),
        "{}",
        cross.text
    );
}
