use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, run_session};
use lampas_core::GraphicsApi;
use lampas_direct3d::file as direct3d_file;
use lampas_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};
use lampas_metal::file as metal_file;
use lampas_model::direct3d as md3;
use lampas_model::metal as md_metal;
use lampas_model::{DiagnosticMessage, DiagnosticSeverity, Record as VulkanRecord};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-diagnostics-{name}-{}-{sequence}",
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

fn run_command(line: String) -> Reply {
    let mut input = line;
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
    assert_eq!(replies.len(), 1, "{text}");
    replies.remove(0)
}

fn message(
    frame: Option<u32>,
    event: Option<u32>,
    severity: DiagnosticSeverity,
) -> DiagnosticMessage {
    DiagnosticMessage {
        frame,
        event,
        recording: None,
        command: None,
        severity,
        category: "validation".to_owned(),
        id: "VUID-test".to_owned(),
        message: "validation failure".to_owned(),
    }
}

fn write_vulkan(path: &Path) {
    let target = SpoolTarget::beside(path);
    let mut objects = ChunkSpool::new(&target);
    let environment = VulkanRecord::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    let mut frames = ChunkSpool::new(&target);
    for record in [
        VulkanRecord::FrameBegin(1),
        VulkanRecord::Diagnostic(message(Some(1), Some(2), DiagnosticSeverity::Warning)),
    ] {
        frames
            .push(
                record.chunk_id(),
                record.category(),
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    frames
        .push(
            ids::FRAME_END,
            Category::Metadata,
            &VulkanRecord::FrameEnd(1).encode().unwrap(),
        )
        .unwrap();
    let contents = ChunkSpool::new(&target);
    let recordings = ChunkSpool::new(&target);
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

fn write_direct3d(path: &Path) {
    direct3d_file::write(
        path,
        &[
            md3::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
            md3::Record::CaptureInfo(md3::CaptureInfo {
                tool_version: "0.1.0".to_owned(),
                feature_level: 0xc000,
                executable: "probe.exe".to_owned(),
                started_unix_seconds: 1,
                process_id: 2,
            }),
            md3::Record::Device(md3::DeviceInfo {
                name: "adapter".to_owned(),
                adapter_luid: 3,
            }),
            md3::Record::Diagnostic(message(Some(1), Some(2), DiagnosticSeverity::Error)),
            md3::Record::Queue {
                id: lampas_core::ObjectId::from_raw(10),
                queue: md3::QueueDesc {
                    queue_type: 0,
                    priority: 0,
                    flags: 0,
                    node_mask: 0,
                },
                timestamp_frequency: 1,
            },
            md3::Record::FrameBegin(1),
            md3::Record::Submission {
                frame: 1,
                submission: md3::Submission::Execute {
                    queue: lampas_core::ObjectId::from_raw(10),
                    commands: Vec::new(),
                },
            },
            md3::Record::FrameEnd(1),
        ],
    )
    .unwrap();
}

fn write_metal(path: &Path) {
    metal_file::write(
        path,
        &[
            md_metal::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
            md_metal::Record::CaptureInfo(md_metal::CaptureInfo {
                tool_version: "0.1.0".to_owned(),
                executable: "probe".to_owned(),
                started_unix_seconds: 1,
                process_id: 2,
            }),
            md_metal::Record::Device(md_metal::DeviceInfo {
                name: "Apple GPU".to_owned(),
                registry_id: 3,
            }),
            md_metal::Record::Diagnostic(message(None, Some(2), DiagnosticSeverity::Info)),
            md_metal::Record::FrameBegin(1),
            md_metal::Record::FrameEnd(1),
        ],
    )
    .unwrap();
}

#[test]
fn diagnostics_command_filters_reports_text_and_json_for_each_api() {
    let directory = TempDir::new("apis");
    for (name, write, severity) in [
        ("vulkan", write_vulkan as fn(&Path), "warning"),
        ("direct3d", write_direct3d, "error"),
        ("metal", write_metal, "info"),
    ] {
        let capture = directory.path().join(format!("{name}.lcap"));
        write(&capture);
        let path = quoted(&capture);
        let text = run_command(format!("diagnostics {path}"));
        assert_eq!(text.code, 0, "{name}: {}", text.text);
        assert!(
            text.text.contains(&format!("severity={severity}")),
            "{name}: {}",
            text.text
        );
        assert!(
            text.text.contains("diagnostic index=0"),
            "{name}: {}",
            text.text
        );
        let json = run_command(format!("diagnostics {path} --event 2 --json"));
        assert_eq!(json.code, 0, "{name}: {}", json.text);
        let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
        assert_eq!(parsed["frame"], 1, "{name}");
        assert_eq!(parsed["total"], 1, "{name}");
        assert_eq!(parsed["diagnostics"][0]["severity"], severity, "{name}");
        assert_eq!(parsed["diagnostics"][0]["event"], 2, "{name}");
        assert_eq!(parsed["diagnostics"][0]["message"], "validation failure");
        let filtered = run_command(format!("diagnostics {path} --severity corruption --json"));
        assert_eq!(filtered.code, 0, "{name}: {}", filtered.text);
        let parsed: serde_json::Value = serde_json::from_str(&filtered.text).unwrap();
        assert_eq!(parsed["total"], 0, "{name}");
        let category = run_command(format!("diagnostics {path} --category missing --json"));
        assert_eq!(category.code, 0, "{name}: {}", category.text);
        let parsed: serde_json::Value = serde_json::from_str(&category.text).unwrap();
        assert_eq!(parsed["total"], 0, "{name}");
    }
}

#[test]
fn diagnostics_rejects_empty_and_unknown_filters() {
    let directory = TempDir::new("filters");
    let capture = directory.path().join("vulkan.lcap");
    write_vulkan(&capture);
    let path = quoted(&capture);
    let severity = run_command(format!("diagnostics {path} --severity bogus"));
    assert_eq!(severity.code, 1);
    assert!(severity.text.contains("unknown severity \"bogus\""));
    let category = run_command(format!("diagnostics {path} --category ,"));
    assert_eq!(category.code, 1);
    assert!(category.text.contains("category filter must not be empty"));
    let aliases = run_command(format!(
        "diagnostics {path} --severity warn --category VALIDATION"
    ));
    assert_eq!(aliases.code, 0, "{}", aliases.text);
    assert!(
        aliases.text.contains("diagnostics 1 frame=1"),
        "{}",
        aliases.text
    );
}

#[test]
fn audit_command_aggregates_each_api_and_filters_by_severity() {
    let directory = TempDir::new("audit");
    for (name, write, severity, expected_severity) in [
        ("vulkan", write_vulkan as fn(&Path), "warning", "warning"),
        ("direct3d", write_direct3d, "error", "error"),
        ("metal", write_metal, "info", "info"),
    ] {
        let capture = directory.path().join(format!("{name}.lcap"));
        write(&capture);
        let path = quoted(&capture);
        let text = run_command(format!("audit {path}"));
        assert_eq!(text.code, 0, "{name}: {}", text.text);
        assert!(
            text.text.contains(&format!("severity={expected_severity}")),
            "{name}: {}",
            text.text
        );
        assert!(
            text.text.contains("category=diagnostic"),
            "{name}: {}",
            text.text
        );
        let json = run_command(format!("audit {path} --json"));
        assert_eq!(json.code, 0, "{name}: {}", json.text);
        let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
        assert_eq!(parsed["frame"], 1, "{name}");
        assert_eq!(parsed["total"], 1, "{name}");
        assert_eq!(parsed["findings"][0]["severity"], severity, "{name}");
        assert_eq!(parsed["findings"][0]["event"], 2, "{name}");
        let filtered = run_command(format!("audit {path} --severity error --json"));
        assert_eq!(filtered.code, 0, "{name}: {}", filtered.text);
        let parsed: serde_json::Value = serde_json::from_str(&filtered.text).unwrap();
        let expected_total = usize::from(expected_severity == "error");
        assert_eq!(parsed["total"], expected_total, "{name}");
        let failed = run_command(format!("audit {path} --fail-on {expected_severity}"));
        assert_eq!(failed.code, 3, "{name}: {}", failed.text);
        assert!(
            failed.text.contains("audit frame=1"),
            "{name}: {}",
            failed.text
        );
        assert!(
            failed.text.contains(&format!(
                "error: audit found 1 finding(s) at or above {expected_severity}"
            )),
            "{name}: {}",
            failed.text
        );
        let passed = run_command(format!("audit {path} --fail-on critical"));
        assert_eq!(passed.code, 0, "{name}: {}", passed.text);
    }
}
