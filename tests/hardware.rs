#![cfg(target_os = "windows")]

mod support;

use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_model::ContentStage;
use lampas_model::direct3d as md;
use lampas_model::direct3d11 as md11;
use lampas_model::vulkan::{Content, Object};
use std::fs;

fn event_id<'a>(events: &'a str, kind: &str) -> Option<&'a str> {
    events.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let first = fields.next()?;
        if first == "event" {
            let id = fields.next()?;
            let label = fields.next()?;
            label
                .to_ascii_lowercase()
                .starts_with(&kind.to_ascii_lowercase())
                .then_some(id)
        } else {
            fields.next()?;
            (fields.next()? == kind).then_some(first)
        }
    })
}

#[test]
fn direct3d11_persistent_mapped_buffer_changes_between_frames_replay_identically_hardware() {
    let directory = support::TempDir::new("d3d11-mapped-hardware-persistent");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "mapped-probe",
        "d3d11_mapped",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("mapped.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);
    let capture =
        lampas_direct3d::d3d11::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .expect("mapped capture loads");
    let frames: Vec<u32> = capture.frame_indices().into_iter().collect();
    assert!(frames.len() >= 2, "mapped capture holds two frames");
    let (resource_id, _) = capture
        .resources
        .iter()
        .find(|(_, entry)| {
            matches!(
                &entry.resource.kind,
                md11::ResourceKind::Buffer(buffer)
                    if buffer.byte_width == 1024 && buffer.usage == 2
            )
        })
        .expect("mapped capture holds the dynamic mapped buffer");
    let contents: Vec<Vec<u8>> = frames
        .iter()
        .filter_map(|frame| capture.content(*frame, *resource_id, ContentStage::Start))
        .map(<[u8]>::to_vec)
        .collect();
    assert!(
        contents.len() >= 2,
        "mapped capture holds start content for both frames"
    );
    assert_ne!(
        contents[0], contents[1],
        "mapped buffer start content must not be reused between frames"
    );
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "mapped capture validation",
    );
    let replay = support::run_ok(&registry, &["replay", &capture_arg], "mapped buffer replay");
    assert!(
        replay.contains("compare identical"),
        "mapped buffer replay must compare identical:\n{replay}"
    );
}

#[test]
fn direct3d12_pipeline_library_unbind_and_enhanced_barrier_range_hardware() {
    let directory = support::TempDir::new("d3d12-compat-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "compat-probe",
        "d3d12_compat",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("compat.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);
    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .expect("compat capture loads");
    assert!(
        capture.frame_indices().len() >= 2,
        "capture must hold two frames"
    );
    let mut unbound_index = false;
    let mut enhanced_all_mips = false;
    let mut draws = 0usize;
    let mut dispatches = 0usize;
    let mut pipelines_used = std::collections::BTreeSet::new();
    for &frame in &capture.frame_indices() {
        let entry = capture.frames.get(&frame).expect("captured frame exists");
        for command in entry.commands() {
            match command {
                md::Command::IASetIndexBuffer { view: None } => unbound_index = true,
                md::Command::EnhancedBarriers { barriers } => {
                    for barrier in barriers {
                        if let md::EnhancedBarrier::Texture { range, .. } = barrier
                            && range.num_mip_levels == 0
                            && range.index_or_first_mip == 0
                        {
                            enhanced_all_mips = true;
                        }
                    }
                }
                md::Command::DrawInstanced { .. } | md::Command::DrawIndexedInstanced { .. } => {
                    draws += 1;
                }
                md::Command::Dispatch { .. } => dispatches += 1,
                md::Command::SetPipelineState { pipeline: Some(id) } => {
                    pipelines_used.insert(*id);
                }
                _ => {}
            }
        }
    }
    assert!(
        unbound_index,
        "capture must record IASetIndexBuffer(nullptr)"
    );
    assert!(
        enhanced_all_mips,
        "capture must record enhanced texture barrier with NumMipLevels=0"
    );
    assert!(
        draws >= 4,
        "capture must record indexed and unindexed draws"
    );
    assert!(
        dispatches >= 4,
        "capture must record library-loaded dispatches"
    );
    assert!(
        pipelines_used.len() >= 3,
        "capture must reference loaded graphics, compute and stream pipelines"
    );
    let graphics_pipelines = capture
        .pipelines
        .values()
        .filter(|desc| matches!(desc, md::PipelineDesc::Graphics(_)))
        .count();
    let compute_pipelines = capture
        .pipelines
        .values()
        .filter(|desc| matches!(desc, md::PipelineDesc::Compute(_)))
        .count();
    let stream_pipelines = capture
        .pipelines
        .values()
        .filter(|desc| matches!(desc, md::PipelineDesc::Stream(_)))
        .count();
    assert!(
        graphics_pipelines >= 2 && compute_pipelines >= 2 && stream_pipelines >= 2,
        "capture must model created and library-loaded pipelines: graphics={graphics_pipelines} compute={compute_pipelines} stream={stream_pipelines}"
    );
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "compat capture validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "compat replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "compat replay is not clean:\n{replay}"
    );
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "compat audit");
    assert!(
        !audit.contains("category=sync"),
        "compat capture raised sync findings:\n{audit}"
    );
    assert!(
        !audit.contains("category=pipeline"),
        "compat capture raised pipeline findings:\n{audit}"
    );
}

#[test]
fn direct3d12_state_object_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("d3d12-state-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "state-probe",
        "d3d12_state",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("state.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    support::run_ok(&registry, &["validate", &capture_arg], "state validation");
    let pipelines = support::run_ok(&registry, &["pipelines", &capture_arg], "state pipelines");
    assert!(
        pipelines.contains("state-object") && pipelines.contains("programs=1"),
        "state capture omits the generic program state objects:\n{pipelines}"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "state replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "state replay is not clean:\n{replay}"
    );
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "state audit");
    assert!(
        !audit.contains("category=sync"),
        "state capture raised sync findings:\n{audit}"
    );
    assert!(
        !audit.contains("category=pipeline"),
        "state capture raised pipeline findings:\n{audit}"
    );
}

#[test]
fn direct3d12_work_graph_probe_captures_replays_and_audits_hardware() {
    let directory = support::TempDir::new("d3d12-work-graph-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "workgraph-probe",
        "d3d12_work_graph",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("workgraph.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "work graph capture validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "work graph replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "work graph replay is not clean:\n{replay}"
    );
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "work graph audit");
    assert!(
        !audit.contains("category=sync") && !audit.contains("category=pipeline"),
        "work graph capture raised findings:\n{audit}"
    );
    let events = support::run_ok(&registry, &["events", &capture_arg], "work graph events");
    let event = event_id(&events, "dispatch-graph")
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("work graph capture omits dispatch-graph:\n{events}"));
    let draw = support::run_ok(
        &registry,
        &["draw", &capture_arg, &event],
        "work graph draw",
    );
    assert!(
        draw.contains("state-object-workgraph program=ProbeWorkGraph nodes=3"),
        "work graph draw omits its state object or nodes:\n{draw}"
    );
    assert!(
        draw.contains("local-root-parameter node=LeafNode")
            && draw.contains("constants=0500000003000000")
            && draw.contains("binding stage=node kind=srv set=1 binding=0")
            && draw.contains("node=AuditNode"),
        "work graph draw omits local root parameters or node bindings:\n{draw}"
    );
    let constants = support::run_ok(
        &registry,
        &["constants", &capture_arg, &event, "--stage", "compute"],
        "work graph constants",
    );
    assert!(
        constants.contains("constants 2")
            && constants.contains("path=localBase")
            && constants.contains("value=5")
            && constants.contains("path=localScale")
            && constants.contains("value=3"),
        "work graph constants omit the local root constants:\n{constants}"
    );
    let sync = support::run_ok(&registry, &["sync", &capture_arg], "work graph sync");
    assert!(
        sync.contains("name=work-graph-backing")
            && sync.contains("name=work-graph-output")
            && sync.contains("name=work-graph-local-output")
            && sync.contains("diagnostics=0"),
        "work graph sync omits backing or output transitions:\n{sync}"
    );

    let unbound_path = directory.path().join("workgraph-unbound.lcap");
    let unbound_arg = unbound_path.to_string_lossy().into_owned();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "workgraph-unbound-probe",
        "d3d12_work_graph",
        &[],
        &[("LAMPAS_PROBE_MODE", "unbound")],
    ) else {
        return;
    };
    if !target.capture_or_skip(&unbound_path, 1, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &unbound_arg],
        "work graph unbound validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &unbound_arg, "--validate"],
        "work graph unbound replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "work graph unbound replay is not clean:\n{replay}"
    );
    let audit = support::run_ok(
        &registry,
        &["audit", &unbound_arg],
        "work graph unbound audit",
    );
    assert!(
        audit.contains("category=pipeline")
            && audit.contains("code=unbound-shader-binding")
            && audit.contains("auditInput")
            && audit.contains("set 1 binding 0"),
        "work graph unbound audit omits the missing node binding:\n{audit}"
    );
}

#[test]
fn direct3d12_depth_uav_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("d3d12-depth-uav-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "depth-uav-probe",
        "d3d12_depth_uav",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("depth-uav.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "depth UAV validation",
    );
    let summary = support::run_ok(&registry, &["summary", &capture_arg], "depth UAV summary");
    assert!(
        summary.contains("depthUav supported"),
        "depth UAV summary omits the depth UAV capability:\n{summary}"
    );
    let resources = support::run_ok(
        &registry,
        &["resources", &capture_arg],
        "depth UAV resources",
    );
    assert!(
        resources.contains("depth-uav-float") && resources.contains("depth-uav-16"),
        "depth UAV capture omits the cleared depth UAV textures:\n{resources}"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "depth UAV replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "depth UAV replay is not clean:\n{replay}"
    );
}

#[test]
fn direct3d12_persistent_mapped_buffer_changes_between_frames_replay_identically_hardware() {
    let directory = support::TempDir::new("d3d-mapped-hardware-persistent");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "mapped-probe",
        "d3d12_mapped",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("mapped.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);
    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .expect("mapped capture loads");
    let frames: Vec<u32> = capture.frame_indices().into_iter().collect();
    assert!(frames.len() >= 2, "mapped capture holds two frames");
    let reuse: Vec<u64> = capture
        .resources
        .iter()
        .filter(|(_, resource)| resource.name == "reuse-buffer")
        .filter_map(|(id, _)| capture.buffer_addresses.get(id).copied())
        .collect();
    assert!(reuse.len() >= 2, "mapped capture holds recreated buffers");
    let mut seen = std::collections::BTreeSet::new();
    assert!(
        reuse.iter().any(|address| !seen.insert(*address)),
        "recreated upload buffers must reuse a GPU address between frames"
    );
    let upload = capture
        .resources
        .values()
        .find(|resource| {
            resource.name == "upload-source" || resource.resource.name == "upload-source"
        })
        .expect("mapped capture holds the upload-source buffer");
    let contents: Vec<&[u8]> = frames
        .iter()
        .filter_map(|frame| capture.content(*frame, upload.id, ContentStage::Start))
        .collect();
    assert!(
        contents.len() >= 2,
        "mapped capture holds start content for both frames"
    );
    assert_ne!(
        contents[0], contents[1],
        "mapped buffer start content must not be reused between frames"
    );
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "mapped capture validation",
    );
    let replay = support::run_ok(&registry, &["replay", &capture_arg], "mapped buffer replay");
    assert!(
        replay.contains("compare identical"),
        "mapped buffer replay must compare identical:\n{replay}"
    );
}

#[test]
fn direct3d12_ray_tracing_probe_reports_sbt_and_overlap_hardware() {
    let directory = support::TempDir::new("direct3d-ray-tracing-diagnostics");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "ray-tracing-probe",
        "d3d12_ray_tracing",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("ray-tracing.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "ray tracing capture validation",
    );
    let sbt = support::run_ok(
        &registry,
        &["sbt", &capture_arg],
        "Direct3D 12 shader binding tables",
    );
    assert!(
        sbt.contains("dispatches=1")
            && sbt.contains("unmatched=0")
            && sbt.contains("name=RayGen")
            && sbt.contains("name=HitGroup")
            && sbt.contains("shaders=ClosestHit,AnyHit"),
        "sbt does not resolve the Direct3D 12 shader binding tables:\n{sbt}"
    );
    let overlap = support::run_ok(
        &registry,
        &["overlap", &capture_arg],
        "Direct3D 12 instance overlap",
    );
    assert!(
        overlap.contains("structures=1") && overlap.contains("instances=2"),
        "overlap omits the Direct3D 12 top level instances:\n{overlap}"
    );
    let unused = support::run_ok(&registry, &["unused", &capture_arg], "Direct3D 12 unused");
    assert!(
        !unused.contains("probe-blas"),
        "Direct3D 12 top level instance references are not treated as reads:\n{unused}"
    );
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "Direct3D 12 audit");
    let blas_unused = audit
        .lines()
        .any(|line| line.contains("category=unused-target") && line.contains("probe-blas"));
    assert!(
        !blas_unused
            && !audit.contains("category=frame-warning")
            && !audit.contains("severity=error"),
        "Direct3D 12 ray tracing audit reports false positives:\n{audit}"
    );
}

fn decode_picture(command: &md::Command) -> Option<&[u8]> {
    let md::Command::VideoDecodeFrame { input, .. } = command else {
        return None;
    };
    input
        .frame_arguments
        .first()
        .map(|argument| argument.data.as_slice())
}

#[test]
fn video_decode_p_frame_capture_start_replays_identically_hardware() {
    let directory = support::TempDir::new("d3d-video-decode-prestate");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "video-decode",
        "d3d12_video_decode",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("video.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 4, 30) {
        return;
    }
    drop(target);

    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .expect("video decode capture loads");
    let frames: Vec<u32> = capture.frame_indices();
    assert_eq!(frames.len(), 4, "capture must hold four frames");

    let prestate_first = capture
        .video_prestate
        .iter()
        .flat_map(|prestate| prestate.submission.commands())
        .find_map(decode_picture)
        .expect("pre-window video decode command is captured");
    assert_eq!(
        prestate_first.get(4),
        Some(&0),
        "pre-window decode must be the reference picture producer"
    );

    for &frame in &frames {
        let entry = capture.frames.get(&frame).expect("captured frame exists");
        let first = entry
            .commands()
            .find_map(decode_picture)
            .unwrap_or_else(|| panic!("frame {frame} must contain a video decode command"));
        assert_ne!(
            first.get(4),
            Some(&0),
            "frame {frame} must start with a P frame whose reference predates the capture window"
        );
    }

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "video decode capture validation",
    );
    for &frame in &frames {
        let frame_arg = frame.to_string();
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
            "video decode replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validation errors 0"),
            "video decode frame {frame} replay is not clean:\n{replay}"
        );
    }
}

fn assert_indirect_audit(api: &str, probe: &str) {
    let directory = support::TempDir::new(&format!("indirect-audit-{probe}"));
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        api,
        probe,
        probe,
        &[],
        &[("LAMPAS_PROBE_MODE", "indirect_missing")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("indirect-missing.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        &format!("{probe} indirect capture validation"),
    );
    let events = support::run_ok(
        &registry,
        &["events", &capture_arg],
        &format!("{probe} indirect events"),
    );
    assert!(
        events.to_ascii_lowercase().contains("indirect"),
        "{probe} capture omits the indirect draw event:\n{events}"
    );
    let audit = support::run_ok(
        &registry,
        &["audit", &capture_arg],
        &format!("{probe} indirect audit"),
    );
    assert!(
        audit.contains("category=pipeline")
            && audit.contains("code=unbound-vertex-buffer")
            && audit.contains("has no bound vertex buffer"),
        "{probe} indirect audit omits the missing vertex buffer finding:\n{audit}"
    );
}

#[test]
fn direct3d_indirect_draws_report_missing_vertex_buffers_hardware() {
    assert_indirect_audit("direct3d", "d3d11_geometry");
    assert_indirect_audit("direct3d", "d3d12_geometry");
}

#[test]
fn direct3d12_generic_program_vertex_input_audit_hardware() {
    let directory = support::TempDir::new("d3d12-generic-vertex-audit");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    for (mode, expected, detail) in [
        (
            "generic_audit",
            "code=unbound-vertex-buffer",
            "POSITION0 (POSITION) has no bound vertex buffer",
        ),
        (
            "generic_audit_stride",
            "code=vertex-stride-too-small",
            "has stride 8 but POSITION0 (POSITION) reads 12 bytes",
        ),
    ] {
        let name = format!("geometry-{mode}");
        let Some(target) = support::launch_or_skip(
            &registry,
            "direct3d",
            &name,
            "d3d12_geometry",
            &[],
            &[("LAMPAS_PROBE_MODE", mode)],
        ) else {
            continue;
        };
        let capture_path = directory.path().join(format!("{mode}.lcap"));
        let capture_arg = capture_path.to_string_lossy().into_owned();
        if !target.capture_or_skip(&capture_path, 1, 30) {
            continue;
        }
        drop(target);
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            &format!("{mode} validation"),
        );
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--validate"],
            &format!("{mode} replay"),
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validation errors 0"),
            "{mode} replay is not clean:\n{replay}"
        );
        let audit = support::run_ok(
            &registry,
            &["audit", &capture_arg],
            &format!("{mode} audit"),
        );
        assert!(
            audit.contains("category=pipeline")
                && audit.contains(expected)
                && audit.contains(detail),
            "{mode} audit omits the vertex input finding:\n{audit}"
        );
        if mode == "generic_audit_stride" {
            assert!(
                audit.contains("TEXCOORD0 (TEXCOORD) reads 8 bytes at offset 12"),
                "stride audit omits the second attribute:\n{audit}"
            );
        }
    }
}

fn assert_probe_overdraw(api: &str, probe: &str, expect_reflection_io: bool) {
    let directory = support::TempDir::new(&format!("overdraw-{probe}"));
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(&registry, api, probe, probe, &[], &[]) else {
        return;
    };
    let capture_path = directory.path().join(format!("{probe}.lcap"));
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    let overdraw = support::run_ok(&registry, &["overdraw", &capture_arg], "overdraw");
    assert!(
        overdraw.contains("events=6 passes=1 diagnostics=0"),
        "{probe} overdraw summary:\n{overdraw}"
    );
    assert!(
        overdraw.contains("width=64 height=64 fragments=5120 covered=4096 max=2 average=1.25"),
        "{probe} overdraw totals:\n{overdraw}"
    );
    assert!(
        overdraw.lines().any(|line| {
            line.starts_with("overdrawEvent event=")
                && line.contains("fragments=0 covered=0 max=0 average=0")
        }),
        "{probe} overdraw includes the culled draw:\n{overdraw}"
    );
    let events = support::run_ok(&registry, &["events", &capture_arg, "--draws"], "events");
    let draw_ids: Vec<u32> = events
        .lines()
        .filter(|line| line.to_ascii_lowercase().contains("draw"))
        .filter_map(|line| {
            line.split_whitespace()
                .find_map(|token| token.parse::<u32>().ok())
        })
        .collect();
    assert!(
        !draw_ids.is_empty(),
        "{probe} lists no draw event:\n{events}"
    );
    let heatmap_directory = directory.path().join(format!("{probe}-heatmaps"));
    let heatmap_arg = heatmap_directory.to_string_lossy().into_owned();
    let heatmap_output = support::run_ok(
        &registry,
        &["overdraw", &capture_arg, "--dir", &heatmap_arg],
        "overdraw directory",
    );
    assert_eq!(
        heatmap_output, overdraw,
        "{probe} overdraw output changed with --dir"
    );
    let heatmap_files: Vec<_> = std::fs::read_dir(&heatmap_directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    let has_heatmap = |prefix: &str| {
        heatmap_files.iter().any(|path| {
            path.file_name()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|name| name.starts_with(prefix) && name.ends_with(".png"))
                && std::fs::read(path).is_ok_and(|bytes| bytes.starts_with(b"\x89PNG\r\n\x1a\n"))
        })
    };
    assert!(
        has_heatmap("event-"),
        "{probe} overdraw --dir omitted the event heatmap"
    );
    assert!(
        has_heatmap("pass-"),
        "{probe} overdraw --dir omitted the pass heatmap"
    );
    if expect_reflection_io {
        let reflection = support::run_ok(&registry, &["reflection", &capture_arg], "reflection");
        assert!(
            reflection.lines().any(|line| line.starts_with("io ")),
            "{probe} reflection lacks stage io:\n{reflection}"
        );
    }
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "audit");
    assert!(
        !audit.contains("category=shader-interface"),
        "{probe} matching interfaces raised audit findings:\n{audit}"
    );
    assert!(
        !audit.contains("category=pipeline"),
        "{probe} valid pipeline state raised audit findings:\n{audit}"
    );
    let stats = support::run_ok(&registry, &["stats", &capture_arg], "stats");
    assert!(
        stats.contains("anomalies nan=0 posInf=0 negInf=0 negative=0 aboveOne=0"),
        "{probe} stats anomalies:\n{stats}"
    );
    assert!(
        stats
            .lines()
            .any(|line| line.starts_with("histogram r bins=16 ")),
        "{probe} stats lacks a channel histogram:\n{stats}"
    );
    let overlay_path = directory.path().join(format!("{probe}-overlay.png"));
    let overlay_arg = overlay_path.to_string_lossy().into_owned();
    let stats_overlay = support::run_ok(
        &registry,
        &["stats", &capture_arg, "--out", &overlay_arg],
        "stats overlay",
    );
    assert_eq!(
        stats_overlay, stats,
        "{probe} stats output changed with --out"
    );
    let png = std::fs::read(&overlay_path).unwrap();
    assert!(
        png.starts_with(b"\x89PNG\r\n\x1a\n") && png.len() > 8,
        "{probe} stats --out did not write a PNG"
    );
    for id in &draw_ids {
        let single = support::run_ok(
            &registry,
            &["overdraw", &capture_arg, "--event", &id.to_string()],
            "overdraw single event",
        );
        let single_line = single
            .lines()
            .find(|line| line.starts_with("overdrawEvent "))
            .unwrap_or_else(|| panic!("{probe} single overdraw lacks event {id}:\n{single}"));
        let combined_line = overdraw
            .lines()
            .find(|line| line.starts_with(&format!("overdrawEvent event={id} ")))
            .unwrap_or_else(|| panic!("{probe} combined overdraw lacks event {id}:\n{overdraw}"));
        assert_eq!(
            combined_line, single_line,
            "{probe} batched overdraw diverged for event {id}"
        );
    }
    let event = draw_ids[0];
    let geometry = support::run_ok(
        &registry,
        &["geometry", &capture_arg, &event.to_string()],
        "geometry",
    );
    assert!(
        geometry.contains("mesh topology=triangle-list"),
        "{probe} geometry lacks mesh analysis:\n{geometry}"
    );
}

#[test]
fn overdraw_reports_fragment_coverage_across_hardware_apis() {
    assert_probe_overdraw("vulkan", "vk_state", true);
    assert_probe_overdraw("direct3d", "d3d11_state", true);
    assert_probe_overdraw("direct3d", "d3d12_state", false);
}

#[test]
fn vulkan_shader_object_overdraw_batch_matches_single_hardware() {
    let directory = support::TempDir::new("vk-shader-object-overdraw");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "shader-object-graphics-probe",
        "vk_shader_object_graphics",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("shader-object-graphics.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "shader object graphics validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "shader object graphics replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "shader object graphics replay is not clean:\n{replay}"
    );

    let batch = support::run_ok(
        &registry,
        &["overdraw", &capture_arg],
        "shader object overdraw batch",
    );
    assert!(
        batch.contains("diagnostics=0"),
        "shader object overdraw batch reported diagnostics:\n{batch}"
    );
    let batch_lines: Vec<&str> = batch
        .lines()
        .filter(|line| line.starts_with("overdrawEvent "))
        .collect();
    assert!(
        batch_lines.len() >= 4,
        "shader object overdraw batch omitted draws:\n{batch}"
    );
    let mut covered = 0usize;
    for (index, line) in batch_lines.iter().enumerate() {
        let event = line
            .split_whitespace()
            .find_map(|token| token.strip_prefix("event="))
            .unwrap_or_else(|| panic!("shader object overdraw line has no event: {line}"));
        let single = support::run_ok(
            &registry,
            &["overdraw", &capture_arg, "--event", event],
            "shader object overdraw single event",
        );
        let single_line = single
            .lines()
            .find(|candidate| candidate.starts_with("overdrawEvent "))
            .unwrap_or_else(|| panic!("single overdraw omitted event {event}:\n{single}"));
        assert_eq!(
            single_line, *line,
            "shader object batched overdraw diverged for event {event}"
        );
        if !line.contains("fragments=0 ") {
            covered += 1;
        }
        if index == 0 {
            assert!(
                line.contains("width=64 height=64") && line.contains("fragments="),
                "shader object overdraw event lacks a resolved target extent:\n{line}"
            );
        }
    }
    assert!(
        covered >= 2,
        "shader object overdraw batch covered too few draws:\n{batch}"
    );
}

#[test]
fn vulkan_overdraw_batch_splits_large_captures_hardware() {
    let directory = support::TempDir::new("vk-overdraw-bulk");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "bulk-overdraw-probe",
        "vk_state",
        &[],
        &[("LAMPAS_PROBE_BULK_DRAWS", "520")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("bulk-overdraw.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "bulk overdraw validation",
    );
    let batch = support::run_ok(
        &registry,
        &["overdraw", &capture_arg],
        "bulk overdraw batch",
    );
    assert!(
        batch.contains("events=526 passes=1 diagnostics=0"),
        "bulk overdraw batch summary:\n{batch}"
    );
    let batch_lines: Vec<&str> = batch
        .lines()
        .filter(|line| line.starts_with("overdrawEvent "))
        .collect();
    assert_eq!(
        batch_lines.len(),
        526,
        "bulk overdraw batch event count:\n{}",
        batch_lines.len()
    );
    for index in [0usize, 255, 256, 511, 512, 525] {
        let line = batch_lines[index];
        let event = line
            .split_whitespace()
            .find_map(|token| token.strip_prefix("event="))
            .unwrap_or_else(|| panic!("bulk overdraw line has no event: {line}"));
        let single = support::run_ok(
            &registry,
            &["overdraw", &capture_arg, "--event", event],
            "bulk overdraw single event",
        );
        let single_line = single
            .lines()
            .find(|candidate| candidate.starts_with("overdrawEvent "))
            .unwrap_or_else(|| panic!("single overdraw omitted event {event}:\n{single}"));
        assert_eq!(
            single_line, line,
            "bulk batched overdraw diverged for event {event}"
        );
    }
}

#[test]
fn rearm_captures_live_target_repeatedly_hardware() {
    let directory = support::TempDir::new("rearm-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let cases = [
        ("vulkan", "vk_trace", "rearm-vulkan"),
        ("direct3d", "d3d11_state", "rearm-d3d11"),
        ("direct3d", "d3d12_state", "rearm-d3d12"),
    ];
    let mut tested = 0usize;
    for (api, probe, name) in cases {
        let Some(target) = support::launch_or_skip(&registry, api, name, probe, &[], &[]) else {
            continue;
        };
        let first = directory.path().join(format!("{name}-first.lcap"));
        let second = directory.path().join(format!("{name}-second.lcap"));
        if !target.capture_or_skip(&first, 1, 30) {
            continue;
        }
        let armed = support::run_ok(
            &registry,
            &["arm", "--target", name],
            &format!("{name} re-arm"),
        );
        assert_eq!(armed, format!("arm {name}\n"));
        if !target.capture_or_skip(&second, 1, 30) {
            continue;
        }
        drop(target);
        for path in [&first, &second] {
            let arg = path.to_string_lossy().into_owned();
            support::run_ok(
                &registry,
                &["validate", &arg],
                &format!("{name} capture validation"),
            );
        }
        let arg = second.to_string_lossy().into_owned();
        let replay = support::run_ok(
            &registry,
            &["replay", &arg, "--validate"],
            &format!("{name} second capture replay"),
        );
        assert!(
            replay.contains("compare identical"),
            "{name} second capture replay is not identical:\n{replay}"
        );
        tested += 1;
    }
    assert!(tested > 0, "no graphics API supported repeated capture");
}

#[test]
fn vulkan_pipeline_audit_reports_missing_sampler_array_element_and_vertex_buffer_hardware() {
    let directory = support::TempDir::new("vulkan-audit-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) =
        support::launch_or_skip(&registry, "vulkan", "audit-probe", "vk_audit", &[], &[])
    else {
        return;
    };
    let capture_path = directory.path().join("audit.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "vk_audit capture validation",
    );
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "vk_audit audit");
    assert!(
        audit.contains("category=pipeline") && audit.contains("unbound-shader-binding"),
        "audit omits pipeline binding findings:\n{audit}"
    );
    assert!(
        audit.contains("binding 1[1] is not bound"),
        "audit omits the missing descriptor array element:\n{audit}"
    );
    assert!(
        audit.contains("u_missing_sampler") && audit.contains("binding 2 is not bound"),
        "audit omits the missing sampler binding:\n{audit}"
    );
    assert!(
        audit.contains("unbound-vertex-buffer"),
        "audit omits the missing vertex buffer on the indirect draw:\n{audit}"
    );
}

#[test]
fn vulkan_execution_graph_probe_captures_replays_and_audits_hardware() {
    let directory = support::TempDir::new("vulkan-execution-graph-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "execution-graph-probe",
        "vk_execution_graph",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("execution-graph.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "execution graph validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "execution graph replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "execution graph replay is not clean:\n{replay}"
    );
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "execution graph audit");
    assert!(
        !audit.contains("category=sync") && !audit.contains("category=pipeline"),
        "execution graph capture raised findings:\n{audit}"
    );
    let pipelines = support::run_ok(
        &registry,
        &["pipelines", &capture_arg],
        "execution graph pipelines",
    );
    assert!(
        pipelines.contains("executionGraph")
            && pipelines.contains("EntryNode")
            && pipelines.contains("nodes=1"),
        "execution graph pipeline row omits stages or nodes:\n{pipelines}"
    );
    let events = support::run_ok(
        &registry,
        &["events", &capture_arg],
        "execution graph events",
    );
    let event = event_id(&events, "dispatch")
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("execution graph capture omits dispatch:\n{events}"));
    let draw = support::run_ok(
        &registry,
        &["draw", &capture_arg, &event],
        "execution graph draw",
    );
    assert!(
        draw.contains("pipeline-execution-graph"),
        "execution graph dispatch omits its pipeline kind:\n{draw}"
    );
    let sync = support::run_ok(&registry, &["sync", &capture_arg], "execution graph sync");
    assert!(
        sync.contains("kind=barrier") && sync.contains("diagnostics=0"),
        "execution graph sync omits scratch or output barriers:\n{sync}"
    );

    let unbound_path = directory.path().join("execution-graph-unbound.lcap");
    let unbound_arg = unbound_path.to_string_lossy().into_owned();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "execution-graph-unbound-probe",
        "vk_execution_graph",
        &[],
        &[("LAMPAS_PROBE_MODE", "unbound")],
    ) else {
        return;
    };
    if !target.capture_or_skip(&unbound_path, 1, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &unbound_arg],
        "execution graph unbound validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &unbound_arg, "--validate"],
        "execution graph unbound replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "execution graph unbound replay is not clean:\n{replay}"
    );
    let audit = support::run_ok(
        &registry,
        &["audit", &unbound_arg],
        "execution graph unbound audit",
    );
    assert!(
        audit.contains("category=pipeline")
            && audit.contains("code=unbound-shader-binding")
            && audit.contains("set 0 binding 0"),
        "execution graph unbound audit omits the missing binding:\n{audit}"
    );
}

#[test]
fn vulkan_data_graph_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("vulkan-data-graph-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "data-graph-probe",
        "vk_data_graph",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("data-graph.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "data graph validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "data graph replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "data graph replay is not clean:\n{replay}"
    );
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "data graph audit");
    assert!(
        !audit.contains("category=sync") && !audit.contains("category=pipeline"),
        "data graph capture raised findings:\n{audit}"
    );
    let pipelines = support::run_ok(
        &registry,
        &["pipelines", &capture_arg],
        "data graph pipelines",
    );
    assert!(
        pipelines.contains("dataGraph")
            && pipelines.contains("main:graph@")
            && pipelines.contains("resources=2"),
        "data graph pipeline row omits its source or resources:\n{pipelines}"
    );
    let sync = support::run_ok(&registry, &["sync", &capture_arg], "data graph sync");
    assert!(
        sync.contains("resource_kind=tensor") && sync.contains("diagnostics=0"),
        "data graph sync omits its tensor barrier:\n{sync}"
    );
}

struct CapabilityCase {
    mode: &'static str,
    features: &'static [&'static str],
    components: &'static [&'static str],
    output: Option<u32>,
    risk: Option<&'static str>,
    trace: bool,
}

const CAPABILITY_CASES: &[CapabilityCase] = &[
    CapabilityCase {
        mode: "extensions",
        features: &["SplitBarrierEXT", "ConstantDataKHR"],
        components: &[],
        output: None,
        risk: None,
        trace: false,
    },
    CapabilityCase {
        mode: "spirv-types",
        features: &[
            "BFloat16TypeKHR",
            "Float8EXT",
            "Float4EXT",
            "Float6EXT",
            "Float8UnsignedE8M0EXT",
            "MXInt8EXT",
            "BitcastExtractEXT",
            "ReplicatedCompositesEXT",
            "FMAKHR",
            "Shader64BitIndexingEXT",
            "RawAccessChainsNV",
        ],
        components: &[
            "bfloat16",
            "float8_e4m3",
            "float8_e5m2",
            "float6_e2m3",
            "float6_e3m2",
            "float4_e2m1",
            "float8_e8m0",
            "mxint8",
        ],
        output: None,
        risk: None,
        trace: false,
    },
    CapabilityCase {
        mode: "cooperative",
        features: &[
            "CooperativeMatrixKHR",
            "CooperativeMatrixReductionsEXT",
            "CooperativeMatrixConversionsEXT",
            "CooperativeMatrixPerElementOperationsEXT",
            "CooperativeMatrixGetCoordinateEXT",
            "CooperativeMatrixTensorAddressingNV",
            "CooperativeMatrixBlockLoadsNV",
            "TensorAddressingNV",
            "CooperativeMatrixDecodeVectorNV",
        ],
        components: &[],
        output: None,
        risk: None,
        trace: false,
    },
    CapabilityCase {
        mode: "cooperative-layouts",
        features: &["CooperativeMatrixKHR", "CooperativeMatrixLayoutsARM"],
        components: &[],
        output: None,
        risk: None,
        trace: false,
    },
    CapabilityCase {
        mode: "shader-clock",
        features: &["ShaderClockKHR"],
        components: &[],
        output: Some(1),
        risk: Some("replay-capability-risk.shader-clock"),
        trace: true,
    },
    CapabilityCase {
        mode: "cooperative-vector",
        features: &["CooperativeVectorNV"],
        components: &[],
        output: Some(3),
        risk: Some("replay-capability-risk.cooperative-vector-nv"),
        trace: true,
    },
    CapabilityCase {
        mode: "robustness2",
        features: &[],
        components: &[],
        output: Some(1),
        risk: Some("replay-capability-risk.robustness2"),
        trace: true,
    },
    CapabilityCase {
        mode: "untyped-pointers",
        features: &["UntypedPointersKHR"],
        components: &[],
        output: Some(7),
        risk: Some("replay-capability-risk.shader-untyped-pointers"),
        trace: true,
    },
    CapabilityCase {
        mode: "long-vector",
        features: &["LongVectorEXT"],
        components: &[],
        output: Some(7),
        risk: Some("replay-capability-risk.shader-long-vector"),
        trace: true,
    },
    CapabilityCase {
        mode: "push-bank",
        features: &["PushConstantBanksNV"],
        components: &[],
        output: Some(7),
        risk: Some("replay-capability-risk.push-constant-bank"),
        trace: false,
    },
    CapabilityCase {
        mode: "trace-16bit",
        features: &[],
        components: &[],
        output: Some(18),
        risk: None,
        trace: true,
    },
];

fn assert_reflection(reflection: &str, features: &[&str], components: &[&str]) {
    for feature in features {
        assert!(
            reflection.lines().any(|line| {
                line.starts_with("feature ") && line.contains(&format!("name={feature}"))
            }),
            "reflection omits feature {feature}:\n{reflection}"
        );
    }
    for component in components {
        assert!(
            reflection.lines().any(|line| {
                line.starts_with("type ") && line.contains(&format!("component={component}"))
            }),
            "reflection omits component {component}:\n{reflection}"
        );
    }
}

#[test]
fn vulkan_shader_capability_probes_capture_replay_validate_hardware() {
    let directory = support::TempDir::new("vulkan-shader-capabilities");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let mut tested = 0usize;
    for case in CAPABILITY_CASES {
        let name = format!("capabilities-{}", case.mode);
        let environment = [("LAMPAS_PROBE_MODE", case.mode)];
        let Some(target) =
            support::launch_or_skip(&registry, "vulkan", &name, "vk_trace", &[], &environment)
        else {
            continue;
        };
        let capture_path = directory.path().join(format!("{}.lcap", case.mode));
        let capture_arg = capture_path.to_string_lossy().into_owned();
        if !target.capture_or_skip(&capture_path, 1, 30) {
            continue;
        }
        drop(target);

        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            &format!("{} capture validation", case.mode),
        );
        let reflection = support::run_ok(
            &registry,
            &["reflection", &capture_arg],
            &format!("{} shader reflection", case.mode),
        );
        assert_reflection(&reflection, case.features, case.components);

        if let Some(code) = case.risk {
            let audit = support::run_ok(
                &registry,
                &["audit", &capture_arg],
                &format!("{} capture audit", case.mode),
            );
            assert!(
                audit.contains(code),
                "{} audit omits capability risk {code}:\n{audit}",
                case.mode
            );
        }

        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--frame", "1", "--validate"],
            &format!("{} replay", case.mode),
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "{} replay is not clean:\n{replay}",
            case.mode
        );

        if let Some(expected) = case.output {
            let resources = support::run_ok(
                &registry,
                &["resources", &capture_arg],
                &format!("{} resources", case.mode),
            );
            let buffer = resources
                .lines()
                .find_map(|line| {
                    let mut fields = line.split_whitespace();
                    let id = fields.next()?;
                    id.parse::<u32>().ok()?;
                    (fields.next()? == "buffer").then(|| id.to_owned())
                })
                .unwrap_or_else(|| panic!("{} capture omits the output buffer", case.mode));
            let rows = support::run_ok(
                &registry,
                &[
                    "buffer",
                    &capture_arg,
                    "--resource",
                    &buffer,
                    "--format",
                    "u32",
                ],
                &format!("{} output buffer", case.mode),
            );
            let row = format!("\n0 0 {expected}\n");
            assert!(
                rows.contains(&row),
                "{} output buffer does not hold {expected}:\n{rows}",
                case.mode
            );
        }

        if case.trace {
            let events = support::run_ok(
                &registry,
                &["events", &capture_arg],
                &format!("{} events", case.mode),
            );
            let event = event_id(&events, "dispatch")
                .unwrap_or_else(|| panic!("{} capture omits the dispatch event", case.mode));
            let trace = support::run_ok(
                &registry,
                &[
                    "trace",
                    &capture_arg,
                    event,
                    "--stage",
                    "compute",
                    "--invocation",
                    "0",
                    "0",
                    "0",
                    "--validate",
                ],
                &format!("{} shader trace", case.mode),
            );
            assert!(
                trace.contains("trace pipeline ") && trace.contains("validate active messages=0"),
                "{} shader trace is not clean:\n{trace}",
                case.mode
            );
        }
        tested += 1;
    }
    if tested == 0 {
        eprintln!("skipping Vulkan shader capability hardware test: no probe supported");
    }
}

#[test]
fn vulkan_ycbcr_image_mipmaps_replay_degrades_with_validation_hardware() {
    let directory = support::TempDir::new("vulkan-ycbcr-mipmaps");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "ycbcr-probe",
        "vk_trace",
        &[],
        &[("LAMPAS_PROBE_MODE", "ycbcr")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("ycbcr.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "YCbCr mipmaps capture validation",
    );
    let resources = support::run_ok(
        &registry,
        &["resources", &capture_arg],
        "YCbCr mipmaps resources",
    );
    assert!(
        resources.contains("mips=2") && resources.contains("mip=0+2"),
        "capture omits the multi-level YCbCr image or view:\n{resources}"
    );
    assert!(
        resources.contains("model=YCBCR_601"),
        "YCbCr conversion model is not named:\n{resources}"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", "1", "--validate"],
        "YCbCr mipmaps replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "YCbCr mipmaps replay is not clean:\n{replay}"
    );
    assert!(
        replay.contains("recreates it with mipLevels 1 instead of 2")
            && replay.contains("recreates it with levelCount 1 instead of 2"),
        "YCbCr mipmaps replay did not report both clamps:\n{replay}"
    );
}

#[test]
fn vulkan_gpa_probe_captures_profile_counters_and_replays_hardware() {
    let directory = support::TempDir::new("vulkan-gpa");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "gpa-probe",
        "vk_trace",
        &[],
        &[("LAMPAS_PROBE_MODE", "gpa")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("gpa.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(&registry, &["validate", &capture_arg], "GPA validation");
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", "1", "--validate"],
        "GPA replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "GPA replay is not clean:\n{replay}"
    );
    let profile = support::run_ok(
        &registry,
        &["profile", &capture_arg, "--counters", "--validate"],
        "GPA profile counters",
    );
    let needle = "gpa 22:0:0=";
    let value = profile
        .split(needle)
        .nth(1)
        .map(|rest| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
        })
        .and_then(|digits| digits.parse::<u64>().ok())
        .unwrap_or_else(|| panic!("profile omits the captured GPA counter:\n{profile}"));
    assert!(value > 0, "captured GPA counter is zero:\n{profile}");
    assert!(
        !profile.contains("capture holds none"),
        "profile misreports the GPA size query as missing results:\n{profile}"
    );
}

#[test]
fn vulkan_performance_query_probe_captures_profile_counters_and_replays_hardware() {
    let directory = support::TempDir::new("vulkan-performance-query");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "performance-query-probe",
        "vk_trace",
        &[],
        &[("LAMPAS_PROBE_MODE", "performance-query")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("performance-query.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "performance query validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", "1", "--validate"],
        "performance query replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "performance query replay is not clean:\n{replay}"
    );
    let profile = support::run_ok(
        &registry,
        &["profile", &capture_arg, "--counters", "--validate"],
        "performance query profile counters",
    );
    assert!(
        !profile.contains("found no counters") && !profile.contains("captured performance query"),
        "profile omits the captured performance query counters:\n{profile}"
    );
    assert!(
        profile.lines().any(|line| {
            !line.starts_with("event ")
                && !line.starts_with("gpu ")
                && line.split_whitespace().count() >= 6
                && line.contains('=')
        }),
        "profile has no span with performance query counter values:\n{profile}"
    );
}

#[test]
fn vulkan_maintenance_probe_captures_replays_and_reports_extended_sync_hardware() {
    let directory = support::TempDir::new("vulkan-maintenance");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "maintenance-probe",
        "vk_maintenance",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("maintenance.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "maintenance validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", "1", "--validate"],
        "maintenance replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "maintenance replay is not clean:\n{replay}"
    );
    let sync = support::run_ok(&registry, &["sync", &capture_arg], "maintenance sync");
    assert!(
        sync.contains("QUEUE_FAMILY_OWNERSHIP_TRANSFER_USE_ALL_STAGES"),
        "maintenance sync omits ownership all-stages flags:\n{sync}"
    );
    assert!(
        sync.contains("ASYMMETRIC_EVENT"),
        "maintenance sync omits asymmetric event flags:\n{sync}"
    );
}

fn capture_state_scenario(
    registry: &std::path::Path,
    scenario: &str,
    name: &str,
    capture: &std::path::Path,
) -> bool {
    let Some(target) = support::launch_or_skip(
        registry,
        "vulkan",
        name,
        "vk_state",
        &[],
        &[("LAMPAS_PROBE_SCENARIO", scenario)],
    ) else {
        return false;
    };
    target.capture_or_skip(capture, 1, 30)
}

#[test]
fn vulkan_state_capability_scenarios_capture_replay_hardware() {
    let directory = support::TempDir::new("vulkan-state-capabilities");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let mut tested = 0usize;

    let capture = directory.path().join("early-late.lcap");
    if capture_state_scenario(&registry, "early-late", "state-early-late", &capture) {
        let capture_arg = capture.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            "early-late validation",
        );
        let reflection = support::run_ok(
            &registry,
            &["reflection", &capture_arg],
            "early-late reflection",
        );
        assert!(
            reflection.contains("ShaderEarlyAndLateFragmentTestsEXT")
                || reflection.contains("ShaderEarlyAndLateFragmentTestsAMD"),
            "early-late reflection omits the execution feature:\n{reflection}"
        );
        let audit = support::run_ok(&registry, &["audit", &capture_arg], "early-late audit");
        assert!(
            audit.contains("replay-capability-risk.shader-early-and-late-fragment-tests-"),
            "early-late audit omits the replay capability risk:\n{audit}"
        );
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--validate"],
            "early-late replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "early-late replay is not clean:\n{replay}"
        );
        tested += 1;
    }

    let capture = directory.path().join("restart-index.lcap");
    if capture_state_scenario(&registry, "restart-index", "state-restart-index", &capture) {
        let capture_arg = capture.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            "restart-index validation",
        );
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--validate"],
            "restart-index replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "restart-index replay is not clean:\n{replay}"
        );
        let events = support::run_ok(&registry, &["events", &capture_arg], "restart-index events");
        let event = event_id(&events, "draw")
            .map(str::to_owned)
            .unwrap_or_else(|| panic!("restart-index capture omits draw events:\n{events}"));
        let draw = support::run_ok(
            &registry,
            &["draw", &capture_arg, &event],
            "restart-index draw",
        );
        assert!(
            draw.contains("restartIndex=305419896"),
            "restart-index draw omits the custom primitive restart index:\n{draw}"
        );
        tested += 1;
    }

    let capture = directory.path().join("push-bank.lcap");
    if capture_state_scenario(&registry, "push-bank", "state-push-bank", &capture) {
        let capture_arg = capture.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            "push-bank validation",
        );
        let reflection = support::run_ok(
            &registry,
            &["reflection", &capture_arg],
            "push-bank reflection",
        );
        assert!(
            reflection.contains("bank=1") && reflection.contains("PushConstantBanksNV"),
            "push-bank reflection omits the banked push constant block:\n{reflection}"
        );
        let audit = support::run_ok(&registry, &["audit", &capture_arg], "push-bank audit");
        assert!(
            audit.contains("replay-capability-risk.push-constant-bank"),
            "push-bank audit omits the replay capability risk:\n{audit}"
        );
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--validate"],
            "push-bank replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "push-bank replay is not clean:\n{replay}"
        );
        let events = support::run_ok(&registry, &["events", &capture_arg], "push-bank events");
        let event = event_id(&events, "draw")
            .map(str::to_owned)
            .unwrap_or_else(|| panic!("push-bank capture omits draw events:\n{events}"));
        let constants = support::run_ok(
            &registry,
            &["constants", &capture_arg, &event, "--stage", "fragment"],
            "push-bank constants",
        );
        assert!(
            constants.contains("bank=1") && constants.contains("value=(0.25,0.5,0.75,1.0)"),
            "push-bank constants omit the banked values:\n{constants}"
        );
        tested += 1;
    }

    if tested == 0 {
        eprintln!("skipping Vulkan state capability hardware test: no probe supported");
    }
}

#[test]
fn descriptor_heap_host_writes_survive_multi_frame_replay_hardware() {
    let directory = support::TempDir::new("vulkan-descriptor-heap-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "descriptor-heap-probe",
        "vk_descriptor_heap",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("descriptor-heap.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "descriptor heap capture validation",
    );
    let listing = support::run_ok(&registry, &["frames", &capture_arg], "frame listing");
    let frames: Vec<&str> = listing
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|token| token.chars().all(|character| character.is_ascii_digit()))
        .collect();
    assert!(
        frames.len() >= 2,
        "descriptor heap capture holds two frames"
    );
    for frame in &frames[..2] {
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--frame", frame, "--validate"],
            "descriptor heap replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "descriptor heap frame {frame} replay is not clean:\n{replay}"
        );
    }
}

const BUFFER_SIZE: u64 = 256 * 1024;
const CHANGED_INDEX: usize = 17_000;

fn pattern_word(index: usize, alternate: bool) -> u32 {
    let base = (index as u32).wrapping_mul(0x9E37_79B9) ^ 0x1234_5678;
    if alternate && index == CHANGED_INDEX {
        base ^ 0xFFFF_FFFF
    } else {
        base
    }
}

fn buffer_bytes(
    capture: &Capture,
    frame: u32,
    resource: ObjectId,
    stage: ContentStage,
) -> Option<Vec<u8>> {
    let snapshot = capture.resource_content(frame, resource)?.at(stage)?;
    match &snapshot.content {
        Content::Buffer { data, .. } => Some(data.clone()),
        _ => None,
    }
}

#[test]
fn vulkan_host_write_between_frames_capture_replay_hardware() {
    let directory = support::TempDir::new("vulkan-host-write-hardware-between");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "host-write-probe",
        "vk_host_write",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("host-write.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);

    support::run_ok(&registry, &["validate", &capture_arg], "capture validation");
    let mut capture = Capture::load_verified(&capture_path).unwrap();
    let frames: Vec<u32> = capture.frames.iter().copied().take(2).collect();
    assert_eq!(frames.len(), 2, "capture must hold two frames");
    let (first_frame, second_frame) = (frames[0], frames[1]);
    capture
        .attach_content(&capture_path, |frame, _, _| frames.contains(&frame))
        .unwrap();

    let mut buffers: Vec<ObjectId> = capture
        .objects
        .iter()
        .filter_map(|entry| match &entry.object {
            Object::Buffer(buffer) if buffer.size == BUFFER_SIZE => Some(entry.id),
            _ => None,
        })
        .collect();
    buffers.sort();
    assert_eq!(buffers.len(), 2, "probe owns the input and output buffers");

    let mut input = None;
    let mut output = None;
    for resource in buffers {
        let start = buffer_bytes(&capture, second_frame, resource, ContentStage::Start)
            .expect("frame start buffer content");
        let end = buffer_bytes(&capture, second_frame, resource, ContentStage::End)
            .expect("frame end buffer content");
        if start == end {
            input = Some(resource);
        } else {
            output = Some(resource);
        }
    }
    let input = input.expect("read-only input buffer keeps its start content at frame end");
    let output = output.expect("written output buffer changes during the frame");

    let first_start = buffer_bytes(&capture, first_frame, input, ContentStage::Start)
        .expect("first frame input start");
    let first_input_end = buffer_bytes(&capture, first_frame, input, ContentStage::End)
        .expect("first frame input end");
    let first_output_end = buffer_bytes(&capture, first_frame, output, ContentStage::End)
        .expect("first frame output end");
    let second_input_start = buffer_bytes(&capture, second_frame, input, ContentStage::Start)
        .expect("second frame input start");
    let second_input_end = buffer_bytes(&capture, second_frame, input, ContentStage::End)
        .expect("second frame input end");
    let second_output_start = buffer_bytes(&capture, second_frame, output, ContentStage::Start)
        .expect("second frame output start");
    let second_output_end = buffer_bytes(&capture, second_frame, output, ContentStage::End)
        .expect("second frame output end");

    assert_eq!(first_start.len(), BUFFER_SIZE as usize);
    assert_eq!(
        first_input_end, first_start,
        "input stays unchanged through the first frame"
    );
    assert_eq!(
        first_output_end, first_start,
        "first frame output copies the input"
    );
    assert_eq!(
        second_input_start, second_input_end,
        "second frame input keeps its host-written start content"
    );
    assert_eq!(
        second_output_start, first_start,
        "second frame output starts with the first frame result"
    );
    assert_eq!(
        second_output_end, second_input_start,
        "second frame output copies the host-written input"
    );
    assert_ne!(
        second_input_start, first_start,
        "the host write changed frame two input"
    );

    let phase_value = u32::from_le_bytes(
        first_start[CHANGED_INDEX * 4..CHANGED_INDEX * 4 + 4]
            .try_into()
            .unwrap(),
    );
    let alternate = if phase_value == pattern_word(CHANGED_INDEX, false) {
        false
    } else if phase_value == pattern_word(CHANGED_INDEX, true) {
        true
    } else {
        panic!("first frame input carries unexpected word {phase_value:#x}");
    };
    for (index, chunk) in first_start.as_chunks::<4>().0.iter().enumerate() {
        let expected = pattern_word(index, alternate).to_le_bytes();
        assert_eq!(chunk, &expected, "first frame input word {index}");
    }
    for (index, chunk) in second_input_start.as_chunks::<4>().0.iter().enumerate() {
        let expected = pattern_word(index, !alternate).to_le_bytes();
        assert_eq!(chunk, &expected, "second frame input word {index}");
    }

    let raw_path = directory.path().join("second-start.raw");
    let raw_arg = raw_path.to_string_lossy().into_owned();
    let frame_arg = second_frame.to_string();
    let resource_arg = input.raw().to_string();
    support::run_ok(
        &registry,
        &[
            "content",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--resource",
            &resource_arg,
            "--stage",
            "start",
            "--out",
            &raw_arg,
        ],
        "second frame input export",
    );
    assert_eq!(
        std::fs::read(&raw_path).unwrap(),
        second_input_start,
        "exported frame two start content matches the host write"
    );

    for frame in &frames {
        let frame_arg = frame.to_string();
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
            "host write replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "host write frame {frame} replay is not clean:\n{replay}"
        );
        assert!(
            !replay.contains("compare unproven") && !replay.contains("compare differs"),
            "host write frame {frame} replay is not proven:\n{replay}"
        );
    }
}

#[test]
fn vulkan_ray_tracing_probe_reports_sbt_and_overlap_hardware() {
    let directory = support::TempDir::new("vulkan-ray-tracing-diagnostics");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "ray-tracing-probe",
        "vk_ray_tracing",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("ray-tracing.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "ray tracing capture validation",
    );
    let sbt = support::run_ok(
        &registry,
        &["sbt", &capture_arg],
        "ray tracing shader binding tables",
    );
    assert!(
        sbt.contains("dispatches=2") && sbt.contains("unmatched=0"),
        "sbt does not resolve both ray tracing dispatches:\n{sbt}"
    );
    let first_event = sbt
        .lines()
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            (fields.next()? == "dispatch").then_some(())?;
            fields.next()?.strip_prefix("event=")
        })
        .expect("sbt output contains a dispatch");
    let filtered = support::run_ok(
        &registry,
        &["sbt", &capture_arg, "--event", first_event, "--limit", "1"],
        "filtered shader binding tables",
    );
    assert!(
        filtered.contains("dispatches=1") && filtered.contains("shown=1"),
        "sbt event filter or limit was not applied:\n{filtered}"
    );
    let overlap = support::run_ok(
        &registry,
        &["overlap", &capture_arg],
        "ray tracing instance overlap",
    );
    assert!(
        overlap.contains("structures=1") && overlap.contains("instances=4"),
        "overlap omits the ray tracing top level instances:\n{overlap}"
    );
    assert!(
        overlap.contains("first=0 second=1"),
        "overlap omits the touching triangle instances:\n{overlap}"
    );
    let unused = support::run_ok(
        &registry,
        &["unused", &capture_arg],
        "ray tracing unused targets",
    );
    assert!(
        unused.contains("targets=0"),
        "top level instance references are not treated as reads:\n{unused}"
    );
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "ray tracing audit");
    assert!(
        !audit.contains("category=unused-target")
            && !audit.contains("category=frame-warning")
            && !audit.contains("severity=error"),
        "ray tracing audit reports false positives:\n{audit}"
    );
}

#[test]
fn vulkan_extended_feature_probes_replay_and_audit_clean_hardware() {
    let directory = support::TempDir::new("vulkan-extended-feature-audit");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let mut tested = 0usize;
    for probe in ["vk_descriptor_heap", "vk_dgc", "vk_ray_tracing_nv"] {
        let Some(target) = support::launch_or_skip(&registry, "vulkan", probe, probe, &[], &[])
        else {
            continue;
        };
        let capture_path = directory.path().join(format!("{probe}.lcap"));
        let capture_arg = capture_path.to_string_lossy().into_owned();
        if !target.capture_or_skip(&capture_path, 1, 30) {
            continue;
        }
        drop(target);
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            &format!("{probe} capture validation"),
        );
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--validate"],
            &format!("{probe} replay"),
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "{probe} replay is not clean:\n{replay}"
        );
        let audit = support::run_ok(
            &registry,
            &["audit", &capture_arg],
            &format!("{probe} capture audit"),
        );
        assert!(
            !audit.contains("severity=error")
                && !audit.contains("code=unbound-")
                && !audit.contains("category=frame-warning"),
            "{probe} audit reports false positives:\n{audit}"
        );
        tested += 1;
    }
    if tested == 0 {
        eprintln!("skipping Vulkan extended feature audit hardware test: no probe supported");
    }
}
