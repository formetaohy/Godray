use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, run_session};
use lampas_core::ObjectId;
use lampas_direct3d::d3d11;
use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-views-{name}-{}-{sequence}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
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
    let start = text.find(&prefix).expect("missing sentinel");
    let end = text[start + prefix.len()..]
        .find('\n')
        .map(|offset| start + prefix.len() + offset)
        .unwrap_or(text.len());
    let code = text[start + prefix.len()..end].trim().parse().unwrap();
    Reply {
        text: text[..start].to_owned(),
        code,
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn write_capture(path: &Path) {
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 64,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::View {
            id: id(10),
            view: md::View {
                resource: id(1),
                kind: md::ViewKind::RenderTarget,
                desc: md::ViewDesc::default(),
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::SetRenderTargets {
                    render_targets: vec![Some(id(10))],
                    depth_stencil: None,
                },
                md::Command::DrawInstanced {
                    vertex_count_per_instance: 3,
                    instance_count: 2,
                    start_vertex: 0,
                    start_instance: 0,
                },
            ],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: vec![7; 64],
        },
        md::Record::ContentReuse(lampas_model::ContentReuse {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            source: lampas_model::ContentSource::new(1, ContentStage::Start),
        }),
        md::Record::ContentStats {
            frame: 1,
            stats: lampas_model::ContentCaptureStats {
                captured: 1,
                captured_bytes: 64,
                skipped: 1,
                skipped_bytes: 8,
                reused: 1,
                reused_bytes: 64,
            },
        },
        md::Record::Diagnostic(lampas_model::DiagnosticMessage {
            frame: Some(1),
            event: Some(2),
            recording: None,
            command: None,
            severity: lampas_model::DiagnosticSeverity::Warning,
            category: "state-getting".to_owned(),
            id: "42".to_owned(),
            message: "debug probe warning".to_owned(),
        }),
        md::Record::Fault(lampas_model::direct3d::D3dFaultReport {
            frame: Some(1),
            event: Some(2),
            operation: "DeviceRemovedEvent".to_owned(),
            reason: 0x887A_0005_u32 as i32,
            device_state: 0,
            breadcrumbs: Vec::new(),
            page_fault: None,
            debug_messages: vec![lampas_model::direct3d::D3dDebugMessage {
                frame: Some(1),
                event: Some(2),
                severity: 2,
                category: 7,
                id: 43,
                description: "fault probe warning".to_owned(),
            }],
            call_stack: lampas_core::CallStack::default(),
        }),
    ];
    d3d11::write(path, &records).unwrap();
}

#[test]
fn direct3d11_cli_exposes_unified_event_frame_and_pass_json_views() {
    let directory = TempDir::new("views");
    let capture = directory.path().join("capture.lcap");
    write_capture(&capture);
    let path = quoted(&capture);

    let events = run_command(format!("events {path} --draws --json"));
    assert_eq!(events.code, 0, "{}", events.text);
    let parsed: serde_json::Value = serde_json::from_str(&events.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["total"], 1);
    assert_eq!(parsed["events"][0]["id"], 2);
    assert_eq!(parsed["events"][0]["kind"], "draw");
    assert_eq!(parsed["events"][0]["draw"]["vertex_count"], 3);
    assert_eq!(parsed["events"][0]["draw"]["instance_count"], 2);
    let kind = run_command(format!(
        "events {path} --kind draw --resource 1 --access write --from 2 --to 2 --json"
    ));
    assert_eq!(kind.code, 0, "{}", kind.text);
    let parsed: serde_json::Value = serde_json::from_str(&kind.text).unwrap();
    assert_eq!(parsed["total"], 1);
    assert_eq!(parsed["events"][0]["id"], 2);
    let found = run_command(format!("events {path} --find DRAW --json"));
    assert_eq!(found.code, 0, "{}", found.text);
    let parsed: serde_json::Value = serde_json::from_str(&found.text).unwrap();
    assert_eq!(parsed["total"], 1);
    assert_eq!(parsed["events"][0]["id"], 2);
    let text_filtered = run_command(format!("events {path} --kind draw"));
    assert_eq!(text_filtered.code, 0, "{}", text_filtered.text);
    assert!(
        text_filtered.text.contains("event 2"),
        "{}",
        text_filtered.text
    );
    assert!(
        !text_filtered.text.contains("event 1"),
        "{}",
        text_filtered.text
    );
    assert!(
        text_filtered.text.contains("events 1"),
        "{}",
        text_filtered.text
    );
    let bad_kind = run_command(format!("events {path} --kind nonsense"));
    assert_eq!(bad_kind.code, 1);
    assert!(
        bad_kind.text.contains("unknown event kind \"nonsense\""),
        "{}",
        bad_kind.text
    );

    let frames = run_command(format!("frames {path}"));
    assert_eq!(frames.code, 0, "{}", frames.text);
    assert!(
        frames
            .text
            .contains("frame events passes draws dispatches submissions presents presented"),
        "{}",
        frames.text
    );
    assert!(frames.text.contains("1 2 1 1 0 1 0 -"), "{}", frames.text);
    let frames_json = run_command(format!("frames {path} --json"));
    let parsed: serde_json::Value = serde_json::from_str(&frames_json.text).unwrap();
    assert_eq!(parsed["frames"][0]["frame"], 1);
    assert_eq!(parsed["frames"][0]["events"], 2);
    assert_eq!(parsed["frames"][0]["passes"], 1);
    assert_eq!(parsed["frames"][0]["draws"], 1);

    let passes = run_command(format!("passes {path} --json"));
    assert_eq!(passes.code, 0, "{}", passes.text);
    let parsed: serde_json::Value = serde_json::from_str(&passes.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["passes"][0]["event"], 2);
    assert_eq!(parsed["passes"][0]["kind"], "derived");
    assert_eq!(parsed["passes"][0]["attachments"][0]["resource"], 1);
    assert_eq!(parsed["passes"][0]["attachments"][0]["role"], "color");
    let passes_text = run_command(format!("passes {path}"));
    assert_eq!(passes_text.code, 0, "{}", passes_text.text);
    assert!(
        passes_text
            .text
            .contains("pass index=0 event=2 kind=derived attachments=1"),
        "{}",
        passes_text.text
    );
    assert!(
        passes_text
            .text
            .contains("attachment pass=0 index=0 resource=1 role=color"),
        "{}",
        passes_text.text
    );
    let deps = run_command(format!("passes {path} --deps"));
    assert_eq!(deps.code, 0, "{}", deps.text);
    assert!(
        deps.text
            .contains("pass-graph frame=1 passes=1 edges=0 unused=1"),
        "{}",
        deps.text
    );
    assert!(
        deps.text
            .contains("unused resource=1 kind=buffer name=- event=2 access=write pass=2"),
        "{}",
        deps.text
    );
    assert!(!deps.text.contains("node event=0"), "{}", deps.text);
    let deps_json = run_command(format!("passes {path} --deps --json"));
    assert_eq!(deps_json.code, 0, "{}", deps_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&deps_json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["nodes"][0]["event"], 2);
    assert_eq!(parsed["edges"].as_array().unwrap().len(), 0);
    assert_eq!(parsed["unused"][0]["resource"], 1);
    assert_eq!(parsed["unused"][0]["pass_event"], 2);
    let dot = run_command(format!("passes {path} --dot"));
    assert_eq!(dot.code, 0, "{}", dot.text);
    assert!(dot.text.starts_with("digraph frame_1 {\n"), "{}", dot.text);
    assert!(dot.text.contains("n2 [label="), "{}", dot.text);
    let unused = run_command(format!("unused {path}"));
    assert_eq!(unused.code, 0, "{}", unused.text);
    assert!(
        unused.text.contains("unused frame=1 targets=1"),
        "{}",
        unused.text
    );
    assert!(
        unused
            .text
            .contains("unused resource=1 kind=buffer name=- event=2 access=write pass=2"),
        "{}",
        unused.text
    );
    let unused_json = run_command(format!("unused {path} --json"));
    assert_eq!(unused_json.code, 0, "{}", unused_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&unused_json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["targets"][0]["resource"], 1);
    assert_eq!(parsed["targets"][0]["pass_event"], 2);

    let summary = run_command(format!("summary {path} --json"));
    assert_eq!(summary.code, 0, "{}", summary.text);
    let parsed: serde_json::Value = serde_json::from_str(&summary.text).unwrap();
    assert_eq!(parsed["api"], "Direct3D 11");
    assert_eq!(parsed["format_version"], 2);
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["content_resources"], 1);
    assert_eq!(parsed["content_bytes"], 64);
    assert_eq!(parsed["content_capture"]["captured"], 1);
    assert_eq!(parsed["content_capture"]["reused"], 1);
    assert_eq!(parsed["content_capture"]["reused_bytes"], 64);
    assert_eq!(parsed["content_dedup"]["blocks"], 1);
    assert_eq!(parsed["content_dedup"]["raw_bytes"], 64);
    assert!(parsed["content_dedup"]["stored_bytes"].as_u64().unwrap() > 0);
    assert_eq!(parsed["content_reuse"][0]["frame"], 1);
    assert_eq!(parsed["content_reuse"][0]["resource"], 1);
    assert_eq!(parsed["content_reuse"][0]["source"], "start");
    assert_eq!(parsed["content_reuse"][0]["source_frame"], 1);
    assert_eq!(parsed["memory"]["resources"], 1);
    assert_eq!(parsed["memory"]["bytes"], 64);
    assert_eq!(parsed["memory"]["allocations"], 0);
    assert_eq!(parsed["memory"]["aliased_bytes"], 0);

    let summary_text = run_command(format!("summary {path}"));
    assert_eq!(summary_text.code, 0, "{}", summary_text.text);
    assert!(
        summary_text.text.contains(
            "memory resources=1 bytes=64B unknown=0 backed=0 backed_bytes=0B allocations=0 allocated=0B occupied=0B aliased=0B"
        ),
        "{}",
        summary_text.text
    );

    let validate = run_command(format!("validate {path} --json"));
    assert_eq!(validate.code, 0, "{}", validate.text);
    let parsed: serde_json::Value = serde_json::from_str(&validate.text).unwrap();
    assert_eq!(parsed["valid"], true);
    assert_eq!(parsed["format_version"], 2);
    assert_eq!(parsed["content_capture"]["captured"], 1);
    assert_eq!(parsed["content_capture"]["reused"], 1);
    assert_eq!(parsed["content_dedup"]["blocks"], 1);
    assert_eq!(parsed["content_reuse"][0]["resource"], 1);
    assert_eq!(parsed["memory"]["resources"], 1);
    assert_eq!(parsed["memory"]["bytes"], 64);
    let validate_text = run_command(format!("validate {path}"));
    assert_eq!(validate_text.code, 0, "{}", validate_text.text);
    assert!(
        validate_text.text.contains(
            "contentCapture captured=1 capturedBytes=64 skipped=1 skippedBytes=8 reused=1 reusedBytes=64"
        ),
        "{}",
        validate_text.text
    );
    assert!(
        validate_text.text.contains(
            "memory resources=1 bytes=64B unknown=0 backed=0 backed_bytes=0B allocations=0 allocated=0B occupied=0B aliased=0B"
        ),
        "{}",
        validate_text.text
    );
    assert!(
        validate_text
            .text
            .contains("contentDedup blocks=1 references=1 reusedBlocks=0 rawBytes=64 storedBytes=64 savedBytes=0"),
        "{}",
        validate_text.text
    );

    let resources = run_command(format!("resources {path} --json"));
    assert_eq!(resources.code, 0, "{}", resources.text);
    let parsed: serde_json::Value = serde_json::from_str(&resources.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["resources"][0]["id"], 1);
    assert_eq!(parsed["resources"][0]["kind"], "buffer");
    assert!(parsed["resources"][0]["pixel"].is_null());

    let used = run_command(format!("resources {path} --kind buffer --json"));
    let parsed: serde_json::Value = serde_json::from_str(&used.text).unwrap();
    assert_eq!(parsed["resources"].as_array().unwrap().len(), 1);
    let texture = run_command(format!("resources {path} --kind texture --json"));
    let parsed: serde_json::Value = serde_json::from_str(&texture.text).unwrap();
    assert_eq!(parsed["resources"].as_array().unwrap().len(), 0);

    let usage = run_command(format!("usage {path} 1 --json"));
    assert_eq!(usage.code, 0, "{}", usage.text);
    let parsed: serde_json::Value = serde_json::from_str(&usage.text).unwrap();
    assert_eq!(parsed["resource"]["id"], 1);
    assert_eq!(parsed["resource"]["kind"], "buffer");
    let rows = parsed["rows"].as_array().unwrap();
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|row| row["event"].as_u64().is_some()));
    assert!(rows.iter().any(|row| row["access"] == "write"));
    assert!(rows[0]["command"].as_str().is_some());

    let draw = run_command(format!("draw {path} 2 --json"));
    assert_eq!(draw.code, 0, "{}", draw.text);
    let parsed: serde_json::Value = serde_json::from_str(&draw.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["event"], 2);
    assert!(parsed["command"].as_str().unwrap().contains("draw"));
    assert_eq!(parsed["render_targets"][0]["resource"], 1);
    assert!(parsed["depth"].is_null());
    assert_eq!(parsed["resources"][0], 1);

    let timing = run_command(format!("timing {path} --json"));
    assert_eq!(timing.code, 0, "{}", timing.text);
    let parsed: serde_json::Value = serde_json::from_str(&timing.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["timestamp_frequency"], 0);
    assert_eq!(parsed["total_nanoseconds"], 0.0);
    assert!(parsed["spans"].as_array().unwrap().is_empty());

    let stats = run_command(format!("stats {path} --resource 1 --json"));
    assert_eq!(stats.code, 0, "{}", stats.text);
    let parsed: serde_json::Value = serde_json::from_str(&stats.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["resource"], 1);
    assert_eq!(parsed["kind"], "buffer");
    assert_eq!(parsed["name"], "");
    assert_eq!(parsed["stage"], "end");
    assert!(parsed["event"].is_null());
    assert_eq!(parsed["selection"]["mip_level"], 0);
    assert_eq!(parsed["selection"]["array_layer"], 0);
    assert_eq!(parsed["selection"]["sample"], 0);
    assert!(parsed["selection"]["aspect"].is_null());
    assert!(parsed["selection"]["depth_slice"].is_null());
    assert_eq!(parsed["buffer"]["bytes"], 64);
    assert_eq!(parsed["buffer"]["nonzero"], 64);
    assert_eq!(parsed["buffer"]["min"], 7);
    assert_eq!(parsed["buffer"]["max"], 7);
    assert_eq!(parsed["buffer"]["mean"], 7.0);
    assert_eq!(parsed["buffer"]["distinct"], 1);
    assert!(parsed["image"].is_null());

    let pipelines = run_command(format!("pipelines {path} --json"));
    assert_eq!(pipelines.code, 0, "{}", pipelines.text);
    let parsed: serde_json::Value = serde_json::from_str(&pipelines.text).unwrap();
    assert!(parsed["pipelines"].as_array().unwrap().is_empty());

    let submissions = run_command(format!("submissions {path} --json"));
    assert_eq!(submissions.code, 0, "{}", submissions.text);
    let parsed: serde_json::Value = serde_json::from_str(&submissions.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["submissions"][0]["sequence"], 1);
    assert_eq!(parsed["submissions"][0]["kind"], "execute");
    assert_eq!(parsed["submissions"][0]["queue"], "0");
    assert!(parsed["submissions"][0]["family"].is_null());
    assert_eq!(parsed["submissions"][0]["detail"], "commands 2");

    let calls = run_command(format!("events {path} --calls --json"));
    assert_eq!(calls.code, 0, "{}", calls.text);
    let parsed: serde_json::Value = serde_json::from_str(&calls.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["calls"].as_array().unwrap().len(), 2);
    assert_eq!(parsed["calls"][0]["sequence"], 1);
    assert_eq!(parsed["calls"][0]["queue"], "q0");
    assert_eq!(parsed["calls"][0]["depth"], 0);
    assert!(
        parsed["calls"][0]["call"]
            .as_str()
            .unwrap()
            .contains("render")
    );

    let shaders = run_command(format!("shaders {path} --json"));
    assert_eq!(shaders.code, 0, "{}", shaders.text);
    let parsed: serde_json::Value = serde_json::from_str(&shaders.text).unwrap();
    assert_eq!(parsed["shaders"].as_array().unwrap().len(), 0);

    let reflection = run_command(format!("reflection {path} --json"));
    assert_eq!(reflection.code, 0, "{}", reflection.text);
    let parsed: serde_json::Value = serde_json::from_str(&reflection.text).unwrap();
    assert_eq!(parsed["shaders"].as_array().unwrap().len(), 0);
}

#[test]
fn direct3d11_fault_output_includes_debug_messages_and_context() {
    let directory = TempDir::new("fault");
    let capture = directory.path().join("capture.lcap");
    write_capture(&capture);
    let reply = run_command(format!("fault {}", quoted(&capture)));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(
        reply
            .text
            .contains("fault index=0 frame=1 operation=DeviceRemovedEvent reason=0x887a0005 description=dxgi-error-device-removed deviceState=unknown breadcrumbs=0 pageFault=false event=2"),
        "{}",
        reply.text
    );
    assert!(
        reply
            .text
            .contains("fault-debug fault=0 index=0 frame=1 event=2 severity=warning category=7 id=43 message=\"fault probe warning\""),
        "{}",
        reply.text
    );
    let diagnostics = run_command(format!("diagnostics {}", quoted(&capture)));
    assert_eq!(diagnostics.code, 0, "{}", diagnostics.text);
    assert!(
        diagnostics.text.contains(
            "diagnostic index=0 frame=1 event=2 severity=warning category=state-getting id=42 fault=0 message=\"debug probe warning\""
        ),
        "{}",
        diagnostics.text
    );
    assert!(
        diagnostics
            .text
            .contains("diagnostic-fault index=0 frame=1 event=2 operation=DeviceRemovedEvent"),
        "{}",
        diagnostics.text
    );
    let filtered = run_command(format!(
        "diagnostics {} --severity error --json",
        quoted(&capture)
    ));
    assert_eq!(filtered.code, 0, "{}", filtered.text);
    let parsed: serde_json::Value = serde_json::from_str(&filtered.text).unwrap();
    assert_eq!(parsed["total"], 0);
    let diagnostics_json = run_command(format!(
        "diagnostics {} --severity warning --category state-getting --event 2 --json",
        quoted(&capture)
    ));
    assert_eq!(diagnostics_json.code, 0, "{}", diagnostics_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&diagnostics_json.text).unwrap();
    assert_eq!(parsed["total"], 1);
    assert_eq!(parsed["diagnostics"][0]["event"], 2);
    assert_eq!(parsed["diagnostics"][0]["fault"], 0);
    assert_eq!(parsed["diagnostics"][0]["severity"], "warning");
    assert_eq!(parsed["faults"][0]["diagnostics"], 1);
    let bad_severity = run_command(format!("diagnostics {} --severity loud", quoted(&capture)));
    assert_eq!(bad_severity.code, 1);
    assert!(
        bad_severity.text.contains("unknown severity \"loud\""),
        "{}",
        bad_severity.text
    );
    assert!(
        reply
            .text
            .contains("fault-context fault=0 frame=1 event=2 command=\"draw-instanced vertices 3 instances 2 first 0 first-instance 0\" renderTargets=1 depth=-"),
        "{}",
        reply.text
    );
    let json = run_command(format!("fault {} --json", quoted(&capture)));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["faults"][0]["index"], 0);
    assert_eq!(parsed["faults"][0]["frame"], 1);
    assert_eq!(parsed["faults"][0]["event"], 2);
    assert_eq!(parsed["faults"][0]["operation"], "DeviceRemovedEvent");
    assert_eq!(parsed["faults"][0]["reason"], 0x887a0005_u32);
    assert_eq!(
        parsed["faults"][0]["reason_name"],
        "dxgi-error-device-removed"
    );
    assert_eq!(parsed["faults"][0]["device_state"], 0);
    assert_eq!(parsed["faults"][0]["device_state_name"], "unknown");
    assert!(parsed["faults"][0]["page_fault"].is_null());
    assert_eq!(parsed["faults"][0]["debug_messages"][0]["id"], 43);
    assert_eq!(
        parsed["faults"][0]["debug_messages"][0]["message"],
        "fault probe warning"
    );
    assert_eq!(parsed["debug_messages"].as_array().unwrap().len(), 0);
    assert_eq!(parsed["contexts"][0]["fault"], 0);
    assert_eq!(
        parsed["contexts"][0]["render_targets"],
        serde_json::json!([1])
    );
    assert!(parsed["contexts"][0]["depth"].is_null());
}

fn write_flow_capture(path: &Path) {
    let buffer = || md::ResourceDesc {
        kind: md::ResourceKind::Buffer(md::BufferDesc {
            byte_width: 64,
            usage: 0,
            bind_flags: 0,
            cpu_access_flags: 0,
            misc_flags: 0,
            structure_byte_stride: 0,
        }),
        initial: None,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: buffer(),
        },
        md::Record::Resource {
            id: id(2),
            resource: buffer(),
        },
        md::Record::View {
            id: id(10),
            view: md::View {
                resource: id(1),
                kind: md::ViewKind::RenderTarget,
                desc: md::ViewDesc::default(),
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::ClearRenderTargetView {
                    view: id(10),
                    color: [0.0; 4],
                },
                md::Command::CopyResource {
                    destination: id(2),
                    source: id(1),
                },
                md::Command::CopyResource {
                    destination: id(1),
                    source: id(2),
                },
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(path, &records).unwrap();
}

#[test]
fn direct3d11_flow_traces_producers_and_consumers() {
    let directory = TempDir::new("flow");
    let capture = directory.path().join("capture.lcap");
    write_flow_capture(&capture);
    let path = quoted(&capture);

    let text = run_command(format!("flow {path} 3"));
    assert_eq!(text.code, 0, "{}", text.text);
    assert!(
        text.text.contains("flow frame=1 event=3 kind=copy"),
        "{}",
        text.text
    );
    assert!(text.text.contains("upstream 2"), "{}", text.text);
    assert!(
        text.text
            .contains("edge from=2 to=3 depth=1 resource=2 kind=buffer name=- access=read"),
        "{}",
        text.text
    );
    assert!(
        text.text
            .contains("edge from=1 to=2 depth=2 resource=1 kind=buffer name=- access=read"),
        "{}",
        text.text
    );
    assert!(text.text.contains("downstream 0"), "{}", text.text);

    let json = run_command(format!("flow {path} 2 --depth 1 --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["event"], 2);
    assert_eq!(parsed["kind"], "copy");
    assert_eq!(parsed["upstream"][0]["from"], 1);
    assert_eq!(parsed["upstream"][0]["to"], 2);
    assert_eq!(parsed["upstream"][0]["depth"], 1);
    assert_eq!(parsed["upstream"][0]["resource"], 1);
    assert_eq!(parsed["upstream"][0]["access"], "read");
    assert_eq!(parsed["downstream"][0]["from"], 2);
    assert_eq!(parsed["downstream"][0]["to"], 3);
    assert_eq!(parsed["downstream"][0]["resource"], 2);

    let limited = run_command(format!("flow {path} 3 --depth 1 --json"));
    let parsed: serde_json::Value = serde_json::from_str(&limited.text).unwrap();
    assert_eq!(parsed["upstream"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["upstream"][0]["from"], 2);

    let missing = run_command(format!("flow {path} 99"));
    assert_eq!(missing.code, 1);
    assert!(missing.text.contains("has no event 99"), "{}", missing.text);

    let by_resource = run_command(format!("flow {path} --resource 2 --json"));
    assert_eq!(by_resource.code, 0, "{}", by_resource.text);
    let parsed: serde_json::Value = serde_json::from_str(&by_resource.text).unwrap();
    assert_eq!(parsed["event"], 2);
    assert_eq!(parsed["upstream"][0]["from"], 1);
    assert_eq!(parsed["downstream"][0]["to"], 3);

    let unknown = run_command(format!("flow {path} --resource 99"));
    assert_eq!(unknown.code, 1);
    assert!(
        unknown.text.contains("has no resource 99"),
        "{}",
        unknown.text
    );
    let dynamic_flow = run_command(format!("flow {path} 3 --dynamic"));
    assert_eq!(dynamic_flow.code, 0, "{}", dynamic_flow.text);
    assert_eq!(dynamic_flow.text, text.text);
    let dynamic_usage = run_command(format!("usage {path} 1 --dynamic"));
    assert_eq!(dynamic_usage.code, 0, "{}", dynamic_usage.text);
    assert!(
        dynamic_usage
            .text
            .lines()
            .any(|line| line.starts_with("3 write")),
        "{}",
        dynamic_usage.text
    );
}

fn write_sync_capture(path: &Path) {
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 64,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::TiledResourceBarrier {
                    before: Some(id(1)),
                    after: None,
                },
                md::Command::DrawInstanced {
                    vertex_count_per_instance: 3,
                    instance_count: 1,
                    start_vertex: 0,
                    start_instance: 0,
                },
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(path, &records).unwrap();
}

#[test]
fn direct3d11_sync_reports_tiled_barriers_with_filters_and_json() {
    let directory = TempDir::new("sync");
    let capture = directory.path().join("capture.lcap");
    write_sync_capture(&capture);
    let path = quoted(&capture);

    let text = run_command(format!("sync {path}"));
    assert_eq!(text.code, 0, "{}", text.text);
    assert!(
        text.text.contains("sync frame=1 operations=1"),
        "{}",
        text.text
    );
    assert!(
        text.text
            .contains("op event=1 kind=tiled-resource-barrier resource=1"),
        "{}",
        text.text
    );
    assert!(
        text.text.contains("detail=\"before=1 after=none\""),
        "{}",
        text.text
    );

    let json = run_command(format!("sync {path} --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["operations"][0]["event"], 1);
    assert_eq!(parsed["operations"][0]["kind"], "tiled-resource-barrier");
    assert_eq!(parsed["operations"][0]["resource"], 1);
    assert_eq!(parsed["operations"][0]["resource_kind"], "buffer");
    assert_eq!(parsed["operations"][0]["detail"], "before=1 after=none");
    assert!(parsed["diagnostics"].as_array().unwrap().is_empty());

    let filtered = run_command(format!("sync {path} --resource 1 --event 1 --json"));
    assert_eq!(filtered.code, 0, "{}", filtered.text);
    let parsed: serde_json::Value = serde_json::from_str(&filtered.text).unwrap();
    assert_eq!(parsed["operations"].as_array().unwrap().len(), 1);
    let by_kind = run_command(format!(
        "sync {path} --kind tiled-resource-barrier --from 1 --to 1 --json"
    ));
    assert_eq!(by_kind.code, 0, "{}", by_kind.text);
    let parsed: serde_json::Value = serde_json::from_str(&by_kind.text).unwrap();
    assert_eq!(parsed["operations"].as_array().unwrap().len(), 1);
    let out_of_range = run_command(format!("sync {path} --from 2 --json"));
    assert_eq!(out_of_range.code, 0, "{}", out_of_range.text);
    let parsed: serde_json::Value = serde_json::from_str(&out_of_range.text).unwrap();
    assert!(parsed["operations"].as_array().unwrap().is_empty());
    let bad_range = run_command(format!("sync {path} --from 3 --to 1"));
    assert_eq!(bad_range.code, 1);
    assert!(
        bad_range
            .text
            .contains("event range start 3 is after end 1"),
        "{}",
        bad_range.text
    );
    let empty = run_command(format!("sync {path} --resource 2 --json"));
    assert_eq!(empty.code, 0, "{}", empty.text);
    let parsed: serde_json::Value = serde_json::from_str(&empty.text).unwrap();
    assert!(parsed["operations"].as_array().unwrap().is_empty());
    let other_event = run_command(format!("sync {path} --event 2 --json"));
    assert_eq!(other_event.code, 0, "{}", other_event.text);
    let parsed: serde_json::Value = serde_json::from_str(&other_event.text).unwrap();
    assert!(parsed["operations"].as_array().unwrap().is_empty());
}

#[test]
fn direct3d11_memory_cli_reports_footprints_and_limits() {
    let directory = TempDir::new("memory");
    let capture = directory.path().join("capture.lcap");
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 64,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(2),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
                    width: 4,
                    height: 4,
                    mip_levels: 1,
                    array_size: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    layout: 0,
                }),
                initial: None,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: Vec::new(),
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(&capture, &records).unwrap();
    let path = quoted(&capture);

    let text = run_command(format!("memory {path}"));
    assert_eq!(text.code, 0, "{}", text.text);
    assert!(
        text.text.contains(
            "memory frame=1 resources=2 bytes=128B unknown=0 backed=0 backed_bytes=0B allocations=0 allocated=0B occupied=0B aliased=0B"
        ),
        "{}",
        text.text
    );
    assert!(
        text.text
            .contains("resource 1 kind=buffer name=- bytes=64B placement=committed"),
        "{}",
        text.text
    );
    assert!(
        text.text.contains(
            "resource 2 kind=texture name=- bytes=64B format=R8G8B8A8_UNORM extent=4x4x1 placement=committed"
        ),
        "{}",
        text.text
    );

    let json = run_command(format!("memory {path} --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["totals"]["resources"], 2);
    assert_eq!(parsed["totals"]["bytes"], 128);
    assert_eq!(parsed["totals"]["allocations"], 0);
    assert_eq!(parsed["resources"][0]["id"], 1);
    assert_eq!(parsed["resources"][0]["placement"], "committed");
    assert_eq!(parsed["resources"][1]["kind"], "texture");
    assert_eq!(parsed["resources"][1]["bytes"], 64);
    assert_eq!(parsed["resources"][1]["format"], "R8G8B8A8_UNORM");
    assert_eq!(
        parsed["resources"][1]["extent"],
        serde_json::json!([4, 4, 1])
    );

    let limited = run_command(format!("memory {path} --limit 1 --json"));
    assert_eq!(limited.code, 0, "{}", limited.text);
    let parsed: serde_json::Value = serde_json::from_str(&limited.text).unwrap();
    assert_eq!(parsed["totals"]["resources"], 2);
    assert_eq!(parsed["resources"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["resources"][0]["id"], 1);

    let missing = run_command(format!("memory {path} --frame 9"));
    assert_eq!(missing.code, 1);
    assert!(
        missing.text.contains("frame 9 is missing"),
        "{}",
        missing.text
    );
}

#[test]
fn vulkan_memory_cli_reports_allocations_placements_and_json() {
    use lampas_format::{ChunkSpool, Section, SectionKind, SpoolTarget};
    use lampas_model::Record as VkRecord;
    use lampas_model::vulkan::{Buffer, Memory, MemoryBinding, Object as VkObject};

    let directory = TempDir::new("memory-vulkan");
    let capture = directory.path().join("capture.lcap");
    let target = SpoolTarget::beside(&capture);
    let mut objects = ChunkSpool::new(&target);
    let environment = VkRecord::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    for record in [
        VkRecord::ObjectCreated {
            id: id(10),
            device: None,
            name: "main".to_owned(),
            object: Box::new(VkObject::Memory(Memory {
                allocation_size: 4096,
                memory_type_index: 0,
                dedicated: None,
                external: None,
                device_address_alignment: None,
                allocation_flags: 0,
                device_mask: 0,
            })),
        },
        VkRecord::ObjectCreated {
            id: id(20),
            device: None,
            name: "vbo".to_owned(),
            object: Box::new(VkObject::Buffer(Buffer {
                size: 256,
                usage: 0,
                usage_flags2: false,
                flags: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                external_handle_types: 0,
                device_address_alignment: None,
                memory: MemoryBinding {
                    memory: Some(id(10)),
                    offset: 64,
                    size: 512,
                },
                memory_group: None,
                video_profiles: Vec::new(),
            })),
        },
    ] {
        objects
            .push(
                record.chunk_id(),
                record.category(),
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    let contents = ChunkSpool::new(&target);
    let recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    for record in [VkRecord::FrameBegin(1), VkRecord::FrameEnd(1)] {
        frames
            .push(
                record.chunk_id(),
                record.category(),
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    lampas_format::write(
        &capture,
        lampas_core::GraphicsApi::Vulkan,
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
    let path = quoted(&capture);

    let text = run_command(format!("memory {path}"));
    assert_eq!(text.code, 0, "{}", text.text);
    assert!(
        text.text.contains(
            "memory frame=1 resources=1 bytes=512B unknown=0 backed=0 backed_bytes=0B allocations=1 allocated=4KiB occupied=512B aliased=0B"
        ),
        "{}",
        text.text
    );
    assert!(
        text.text.contains(
            "allocation 10 kind=memory name=main bytes=4KiB memoryType=0 placed=1 assigned=512B occupied=512B aliased=0B unlocated=0 unlocated_bytes=0B"
        ),
        "{}",
        text.text
    );
    assert!(
        text.text.contains(
            "resource 20 kind=buffer name=vbo bytes=512B placement=allocated heap=10 offset=64"
        ),
        "{}",
        text.text
    );

    let json = run_command(format!("memory {path} --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["totals"]["allocated_bytes"], 4096);
    assert_eq!(parsed["totals"]["occupied_bytes"], 512);
    assert_eq!(parsed["allocations"][0]["id"], 10);
    assert_eq!(parsed["allocations"][0]["placed"], 1);
    assert_eq!(parsed["resources"][0]["id"], 20);
    assert_eq!(parsed["resources"][0]["heap"], 10);
    assert_eq!(parsed["resources"][0]["offset"], 64);
}

#[test]
fn audit_command_reports_faults_diagnostics_and_unused_targets() {
    let directory = TempDir::new("audit");
    let capture = directory.path().join("capture.lcap");
    write_capture(&capture);
    let path = quoted(&capture);

    let json = run_command(format!("audit {path} --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["total"], 3);
    assert_eq!(parsed["counts"]["critical"], 1);
    assert_eq!(parsed["counts"]["warning"], 2);
    let findings = parsed["findings"].as_array().unwrap();
    assert_eq!(findings[0]["severity"], "critical");
    assert_eq!(findings[0]["category"], "fault");
    assert_eq!(findings[0]["event"], 2);
    assert!(findings.iter().any(|finding| {
        finding["category"] == "diagnostic"
            && finding["severity"] == "warning"
            && finding["code"] == "42"
            && finding["message"] == "debug probe warning"
    }));
    assert!(findings.iter().any(|finding| {
        finding["category"] == "unused-target"
            && finding["resource"] == 1
            && finding["resource_kind"] == "buffer"
    }));

    let errors = run_command(format!("audit {path} --severity error"));
    assert_eq!(errors.code, 0, "{}", errors.text);
    assert!(
        errors
            .text
            .starts_with("audit frame=1 findings=1 critical=1 error=0 warning=0 info=0\n"),
        "{}",
        errors.text
    );
    assert!(
        !errors.text.contains("category=diagnostic"),
        "{}",
        errors.text
    );

    let failed = run_command(format!("audit {path} --fail-on warning"));
    assert_eq!(failed.code, 3, "{}", failed.text);
    assert!(
        failed.text.contains("audit frame=1 findings=3"),
        "{}",
        failed.text
    );
    assert!(
        failed
            .text
            .contains("error: audit found 3 finding(s) at or above warning"),
        "{}",
        failed.text
    );
    let narrowed = run_command(format!(
        "audit {path} --severity critical --fail-on warning"
    ));
    assert_eq!(narrowed.code, 3, "{}", narrowed.text);
    assert!(
        narrowed
            .text
            .starts_with("audit frame=1 findings=1 critical=1"),
        "{}",
        narrowed.text
    );
    assert!(
        narrowed
            .text
            .contains("error: audit found 3 finding(s) at or above warning"),
        "{}",
        narrowed.text
    );
}

fn write_vulkan_state_capture(path: &Path, base: u32, dispatch_x: u32) {
    use lampas_format::{ChunkSpool, Section, SectionKind, SpoolTarget, ids};
    use lampas_model::Record as VkRecord;
    use lampas_model::vulkan::command::tag;
    use lampas_model::vulkan::{
        ComputePipeline, Object as VkObject, PipelineStage, Recording, RecordingBegin, Shader,
        Specialization, Submission, SubmissionKind,
    };
    use lampas_model::{CommandBlockEncoder, CommandRun};

    let target = SpoolTarget::beside(path);
    let mut objects = ChunkSpool::new(&target);
    let environment = VkRecord::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    let pipeline = id(base + 10);
    let module = id(base + 11);
    for record in [
        VkRecord::Queue(lampas_model::vulkan::QueueInfo {
            id: 0,
            device: 0,
            family: 0,
            index: 0,
        }),
        VkRecord::ObjectCreated {
            id: module,
            device: None,
            name: "shadow".to_owned(),
            object: Box::new(VkObject::Shader(Shader { code: vec![0; 4] })),
        },
        VkRecord::ObjectCreated {
            id: pipeline,
            device: None,
            name: "shadow-pipeline".to_owned(),
            object: Box::new(VkObject::ComputePipeline(ComputePipeline {
                layout: lampas_core::ObjectId::NONE,
                stage: PipelineStage {
                    stage: 20,
                    module,
                    entry_point: "main".to_owned(),
                    specialization: Specialization::default(),
                    mappings: Vec::new(),
                    node: None,
                },
                flags: 0,
                flags2: 0,
                indirect: None,
                subpass_shading: None,
                binaries: Vec::new(),
            })),
        },
    ] {
        objects
            .push(
                record.chunk_id(),
                record.category(),
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    let contents = ChunkSpool::new(&target);
    let recording = base + 2;
    let mut recordings = ChunkSpool::new(&target);
    recordings
        .push(
            ids::COMMAND_BUFFER,
            lampas_format::Category::Command,
            &VkRecord::CommandBuffer {
                id: id(2),
                recording,
                level: 0,
                begin: RecordingBegin::default(),
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    let mut encoder = CommandBlockEncoder::new(recording);
    encoder.emit(|writer| {
        writer.u8(tag::BIND_PIPELINE);
        writer.u32(1);
        writer.u32(pipeline.raw());
    });
    encoder.emit(|writer| {
        writer.u8(tag::DISPATCH);
        writer.u32(dispatch_x);
        writer.u32(1);
        writer.u32(1);
    });
    recordings
        .push(
            ids::COMMAND,
            lampas_format::Category::Command,
            &encoder.finish(),
        )
        .unwrap();
    recordings
        .push(
            ids::COMMAND_INDEX,
            lampas_format::Category::Command,
            &VkRecord::CommandIndex {
                runs: vec![CommandRun {
                    recording,
                    offset: 0,
                    commands: 2,
                }],
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    let mut frames = ChunkSpool::new(&target);
    for record in [
        VkRecord::FrameBegin(1),
        VkRecord::Submit(Submission {
            sequence: 1,
            queue: 0,
            frame_index: 1,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: vec![Recording {
                buffer: id(2),
                recording,
            }],
            waits: Vec::new(),
            signals: Vec::new(),
            fence: lampas_core::ObjectId::NONE,
            counter_pass_index: None,
        }),
        VkRecord::FrameEnd(1),
    ] {
        frames
            .push(
                record.chunk_id(),
                record.category(),
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    lampas_format::write(
        path,
        lampas_core::GraphicsApi::Vulkan,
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
fn vulkan_state_diff_normalizes_independent_capture_identity() {
    let directory = TempDir::new("state-diff-vulkan");
    let left = directory.path().join("left.lcap");
    let right = directory.path().join("right.lcap");
    let other = directory.path().join("other.lcap");
    write_vulkan_state_capture(&left, 0, 1);
    write_vulkan_state_capture(&right, 100, 1);
    write_vulkan_state_capture(&other, 0, 2);
    let left = quoted(&left);
    let right = quoted(&right);
    let other = quoted(&other);

    let events = run_command(format!("events {left}"));
    assert_eq!(events.code, 0, "{}", events.text);
    let event = events
        .text
        .lines()
        .filter(|line| line.contains(" dispatch "))
        .filter_map(|line| line.split_whitespace().next()?.parse::<u32>().ok())
        .next()
        .unwrap_or_else(|| panic!("dispatch event in {}", events.text));

    let identical = run_command(format!(
        "state-diff {left} {event} {event} --right-capture {right} --json"
    ));
    assert_eq!(identical.code, 0, "{}", identical.text);
    let parsed: serde_json::Value = serde_json::from_str(&identical.text).unwrap();
    assert_eq!(parsed["identical"], true, "{}", identical.text);

    let different = run_command(format!(
        "state-diff {left} {event} {event} --right-capture {other}"
    ));
    assert_eq!(different.code, 0, "{}", different.text);
    assert!(
        different.text.starts_with("state-diff identical=0"),
        "{}",
        different.text
    );
    assert!(
        different
            .text
            .contains("difference category=state field=command"),
        "{}",
        different.text
    );

    let failed = run_command(format!(
        "state-diff {left} {event} {event} --right-capture {other} --fail-on-difference"
    ));
    assert_eq!(failed.code, 3, "{}", failed.text);
}
