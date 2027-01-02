#![cfg(target_os = "windows")]

mod support;

use godray_core::ObjectId;
use godray_model::ContentStage;
use godray_model::d3d11 as md11;
use godray_model::d3d12 as md;
use godray_model::vulkan::{Command, Content, Object};
use godray_vulkan::frame::Capture;
use std::fs;

fn event_id<'a>(events: &'a str, kind: &str) -> Option<&'a str> {
    events.lines().find_map(|line| {
        let rest = line.strip_prefix("event ")?;
        let id = rest.split_whitespace().next()?;
        let label = line.split(" label=").nth(1)?.trim_matches('"');
        label
            .to_ascii_lowercase()
            .starts_with(&kind.to_ascii_lowercase())
            .then_some(id)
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
    let capture_path = directory.path().join("mapped.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);
    let capture =
        godray_direct3d::d3d11::Capture::load(&capture_path, godray_format::Verification::Complete)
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
    let capture_path = directory.path().join("compat.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);
    let capture =
        godray_direct3d::d3d12::Capture::load(&capture_path, godray_format::Verification::Complete)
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
    let capture_path = directory.path().join("state.godray");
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
    let capture_path = directory.path().join("workgraph.godray");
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

    let unbound_path = directory.path().join("workgraph-unbound.godray");
    let unbound_arg = unbound_path.to_string_lossy().into_owned();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "workgraph-unbound-probe",
        "d3d12_work_graph",
        &[],
        &[("GODRAY_PROBE_MODE", "unbound")],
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
    let capture_path = directory.path().join("depth-uav.godray");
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
    let capture_path = directory.path().join("mapped.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);
    let capture =
        godray_direct3d::d3d12::Capture::load(&capture_path, godray_format::Verification::Complete)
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
    let capture_path = directory.path().join("ray-tracing.godray");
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
    let acceleration = support::run_ok(
        &registry,
        &["acceleration", &capture_arg],
        "Direct3D 12 acceleration structures",
    );
    assert!(
        acceleration.contains("structures 3")
            && acceleration.matches("kind bottom ").count() >= 2
            && acceleration.matches("geometry 0 triangles").count() >= 2
            && acceleration.contains("source ")
            && !acceleration.contains("restored from captured backing content"),
        "acceleration query does not resolve the compacted bottom level structure:\n{acceleration}"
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

fn sparse_texture_pattern_at(seed: u32, start: usize, len: usize) -> Vec<u8> {
    (0..len)
        .map(|offset| (((start + offset).wrapping_mul(17) + seed as usize * 131 + 7) % 251) as u8)
        .collect()
}

fn sparse_texture_pattern(seed: u32, len: usize) -> Vec<u8> {
    sparse_texture_pattern_at(seed, 0, len)
}

#[test]
fn direct3d12_sparse_texture_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("direct3d12-sparse-texture");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "sparse-texture-probe",
        "d3d12_sparse",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("sparse.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_skip_or_skip(&capture_path, 2, 1, 30) {
        return;
    }
    drop(target);
    let capture =
        godray_direct3d::d3d12::Capture::load(&capture_path, godray_format::Verification::Complete)
            .expect("sparse texture capture loads");
    let frame = capture.select_frame(None).unwrap();
    let find = |name: &str| {
        capture
            .resources
            .values()
            .find(|entry| entry.name == name)
            .map(|entry| entry.id)
            .unwrap_or_else(|| panic!("captured resource {name} is missing"))
    };
    let main = find("sparse-main");
    let mips = find("sparse-mips");
    let main_start = capture
        .sparse_texture_content(frame, main, ContentStage::Start)
        .expect("sparse main texture start content");
    let main_end = capture
        .sparse_texture_content(frame, main, ContentStage::End)
        .expect("sparse main texture end content");
    assert_eq!(
        main_start.tiles.len(),
        8,
        "only mapped main tiles are captured"
    );
    assert_eq!(
        main_end.tiles.len(),
        8,
        "mapped main tiles captured at frame end"
    );
    assert_eq!(
        main_start
            .tiles
            .iter()
            .map(|tile| tile.tile)
            .collect::<Vec<_>>(),
        (0..8).collect::<Vec<_>>()
    );
    let first = sparse_texture_pattern_at(1, 64 * 1024, 64 * 1024);
    assert_eq!(main_start.tiles[1].data, first);
    assert_eq!(main_end.tiles[1].data, first);
    let frame_patterns = [
        sparse_texture_pattern(2, 64 * 1024),
        sparse_texture_pattern(5, 64 * 1024),
    ];
    assert!(frame_patterns.contains(&main_start.tiles[0].data));
    assert!(frame_patterns.contains(&main_end.tiles[0].data));
    assert_ne!(
        main_start.tiles[0].data, main_end.tiles[0].data,
        "frame tile copy is captured across start and end snapshots"
    );
    let mip_start = capture
        .sparse_texture_content(frame, mips, ContentStage::Start)
        .expect("sparse mip texture start content");
    let mip_end = capture
        .sparse_texture_content(frame, mips, ContentStage::End)
        .expect("sparse mip texture end content");
    assert_eq!(mip_start.tiles.len(), 21, "standard mip tiles are captured");
    assert_eq!(
        mip_start
            .subresources
            .iter()
            .map(|entry| (entry.subresource, entry.data.len()))
            .collect::<Vec<_>>(),
        vec![(3, 64 * 64 * 4), (4, 32 * 32 * 4)]
    );
    assert_eq!(mip_end.subresources, mip_start.subresources);
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg],
        "sparse texture replay",
    );
    assert!(
        replay.contains("compare identical"),
        "sparse texture replay did not compare identical:\n{replay}"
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
    let capture_path = directory.path().join("video.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 4, 30) {
        return;
    }
    drop(target);

    let capture =
        godray_direct3d::d3d12::Capture::load(&capture_path, godray_format::Verification::Complete)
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
        &[("GODRAY_PROBE_MODE", "indirect_missing")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("indirect-missing.godray");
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
            &[("GODRAY_PROBE_MODE", mode)],
        ) else {
            continue;
        };
        let capture_path = directory.path().join(format!("{mode}.godray"));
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

#[test]
fn direct3d12_bundle_hierarchy_captures_and_replays_hardware() {
    let directory = support::TempDir::new("d3d12-bundle-hierarchy");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "bundle-probe",
        "d3d12_geometry",
        &[],
        &[("GODRAY_PROBE_MODE", "bundle")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("bundle.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    let events = support::run_ok(&registry, &["events", &capture_arg], "events");
    assert!(
        events
            .lines()
            .any(|line| line.contains("kind=marker") && line.contains("execute-bundle #")),
        "bundle marker missing:\n{events}"
    );
    assert!(
        events
            .lines()
            .any(|line| line.contains("kind=draw depth=1") && line.contains("draw vertices 6")),
        "bundle draw is not nested:\n{events}"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "bundle replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "bundle replay is not clean:\n{replay}"
    );
}

fn assert_probe_overdraw(api: &str, probe: &str, expect_reflection_io: bool) {
    let directory = support::TempDir::new(&format!("overdraw-{probe}"));
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(&registry, api, probe, probe, &[], &[]) else {
        return;
    };
    let capture_path = directory.path().join(format!("{probe}.godray"));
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
    let capture_path = directory.path().join("shader-object-graphics.godray");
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
        &[("GODRAY_PROBE_BULK_DRAWS", "520")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("bulk-overdraw.godray");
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
fn direct3d_overdraw_batch_handles_large_captures_hardware() {
    let cases = [("direct3d", "d3d11_state"), ("direct3d", "d3d12_state")];
    for (api, probe) in cases {
        let directory = support::TempDir::new(&format!("{probe}-overdraw-bulk"));
        let registry = directory.path().join("registry");
        fs::create_dir_all(&registry).unwrap();
        let Some(target) = support::launch_or_skip(
            &registry,
            api,
            &format!("{probe}-bulk-overdraw"),
            probe,
            &[],
            &[("GODRAY_PROBE_BULK_DRAWS", "520")],
        ) else {
            continue;
        };
        let capture_path = directory.path().join("bulk-overdraw.godray");
        let capture_arg = capture_path.to_string_lossy().into_owned();
        if !target.capture_or_skip(&capture_path, 1, 30) {
            continue;
        }
        drop(target);
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            &format!("{probe} bulk overdraw validation"),
        );
        let batch = support::run_ok(
            &registry,
            &["overdraw", &capture_arg],
            &format!("{probe} bulk overdraw batch"),
        );
        assert!(
            batch.contains("events=526 passes=1 diagnostics=0"),
            "{probe} bulk overdraw summary:\n{batch}"
        );
        let lines: Vec<&str> = batch
            .lines()
            .filter(|line| line.starts_with("overdrawEvent "))
            .collect();
        assert_eq!(
            lines.len(),
            526,
            "{probe} bulk overdraw event count:\n{}",
            lines.len()
        );
        for index in [0usize, 255, 511, 512, 525] {
            let line = lines[index];
            let event = line
                .split_whitespace()
                .find_map(|token| token.strip_prefix("event="))
                .unwrap_or_else(|| panic!("{probe} bulk overdraw line has no event: {line}"));
            let single = support::run_ok(
                &registry,
                &["overdraw", &capture_arg, "--event", event],
                &format!("{probe} bulk overdraw single event"),
            );
            let single_line = single
                .lines()
                .find(|candidate| candidate.starts_with("overdrawEvent "))
                .unwrap_or_else(|| {
                    panic!("{probe} single overdraw omitted event {event}:\n{single}")
                });
            assert_eq!(
                single_line, line,
                "{probe} bulk batched overdraw diverged for event {event}"
            );
        }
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
        let first = directory.path().join(format!("{name}-first.godray"));
        let second = directory.path().join(format!("{name}-second.godray"));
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
    let capture_path = directory.path().join("audit.godray");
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
    let capture_path = directory.path().join("execution-graph.godray");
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

    let unbound_path = directory.path().join("execution-graph-unbound.godray");
    let unbound_arg = unbound_path.to_string_lossy().into_owned();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "execution-graph-unbound-probe",
        "vk_execution_graph",
        &[],
        &[("GODRAY_PROBE_MODE", "unbound")],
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
    let capture_path = directory.path().join("data-graph.godray");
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
        mode: "subgroup-partitioned",
        features: &["GroupNonUniformPartitionedEXT"],
        components: &[],
        output: Some(1),
        risk: Some("replay-capability-risk.shader-subgroup-partitioned"),
        trace: true,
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
        let environment = [("GODRAY_PROBE_MODE", case.mode)];
        let Some(target) =
            support::launch_or_skip(&registry, "vulkan", &name, "vk_trace", &[], &environment)
        else {
            continue;
        };
        let capture_path = directory.path().join(format!("{}.godray", case.mode));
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
            &["replay", &capture_arg, "--validate"],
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
        &[("GODRAY_PROBE_MODE", "ycbcr")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("ycbcr.godray");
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
        &["replay", &capture_arg, "--validate"],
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
        &[("GODRAY_PROBE_MODE", "gpa")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("gpa.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(&registry, &["validate", &capture_arg], "GPA validation");
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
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
        &[("GODRAY_PROBE_MODE", "performance-query")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("performance-query.godray");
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
        &["replay", &capture_arg, "--validate"],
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
    let capture_path = directory.path().join("maintenance.godray");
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
        &["replay", &capture_arg, "--validate"],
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
        &[("GODRAY_PROBE_SCENARIO", scenario)],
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

    let capture = directory.path().join("early-late.godray");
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

    let capture = directory.path().join("restart-index.godray");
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

    let capture = directory.path().join("push-bank.godray");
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

    let capture = directory.path().join("modern.godray");
    if capture_state_scenario(&registry, "modern", "state-modern", &capture) {
        let capture_arg = capture.to_string_lossy().into_owned();
        support::run_ok(&registry, &["validate", &capture_arg], "modern validation");
        let loaded = Capture::load_verified(&capture).expect("modern capture loads");
        let boundary = loaded
            .frame_ops
            .iter()
            .find_map(|operation| match operation {
                godray_vulkan::frame::FrameOp::Submit(submission) => {
                    submission.frame_boundary.as_ref()
                }
                _ => None,
            })
            .expect("modern capture preserves frame boundary metadata");
        assert_eq!(boundary.flags & 1, 1);
        assert_eq!(boundary.frame_id, 0x1234);
        assert_eq!(boundary.tag_name, 0x5678);
        assert_eq!(boundary.tag, b"godray-frame-boundary");
        assert_eq!(boundary.images.len(), 1);
        assert!(loaded.objects.iter().any(|entry| {
            matches!(
                &entry.object,
                Object::GraphicsPipeline(pipeline)
                    if pipeline.primitive_restart && pipeline.depth_clamp
            )
        }));
        let audit = support::run_ok(&registry, &["audit", &capture_arg], "modern audit");
        for capability in [
            "frame-boundary",
            "primitive-topology-list-restart",
            "depth-clamp-zero-one",
        ] {
            assert!(
                audit.contains(&format!("replay-capability-risk.{capability}")),
                "modern audit omits {capability} risk:\n{audit}"
            );
        }
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--validate"],
            "modern replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "modern replay is not clean:\n{replay}"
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
    let capture_path = directory.path().join("descriptor-heap.godray");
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
    let capture_path = directory.path().join("host-write.godray");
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
    let capture_path = directory.path().join("ray-tracing.godray");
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
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "ray tracing replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "ray tracing replay is not clean:\n{replay}"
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
        let capture_path = directory.path().join(format!("{probe}.godray"));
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

#[test]
fn vulkan_image_tiling_control_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("vulkan-image-tiling-control");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "image-tiling-control",
        "vk_image_tiling_control",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("image-tiling-control.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "image tiling control validation",
    );
    let resources = support::run_ok(
        &registry,
        &["resources", &capture_arg],
        "image tiling control resources",
    );
    assert!(
        resources.contains("tiling=OPTIMAL") && resources.contains("tilingControl=MIN_SIZE"),
        "image tiling control capture omits the tiled image:\n{resources}"
    );
    let audit = support::run_ok(
        &registry,
        &["audit", &capture_arg],
        "image tiling control audit",
    );
    assert!(
        audit.contains("code=replay-capability-risk.image-tiling-control"),
        "image tiling control audit omits the capability risk:\n{audit}"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "image tiling control replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "image tiling control replay is not clean:\n{replay}"
    );
}

#[test]
fn vulkan_extended_flags_and_zero_initialize_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("vulkan-extended-flags");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "extended-flags",
        "vk_extended_flags",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("extended-flags.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "extended flags validation",
    );
    let capture = Capture::load_verified(&capture_path).unwrap();
    let mut extended_image = false;
    let mut zero_initialized_image = false;
    let mut zero_initialized_memory = false;
    for entry in capture.objects.iter() {
        match &entry.object {
            Object::Image(image) => {
                if image.usage_flags2 && image.create_flags2 && image.usage & 1 != 0 {
                    extended_image = true;
                }
                if image.initial_layout == 1_000_620_000 {
                    zero_initialized_image = true;
                }
            }
            Object::Memory(memory) if memory.allocation_flags & 0x8 != 0 => {
                zero_initialized_memory = true;
            }
            _ => {}
        }
    }
    assert!(
        extended_image,
        "capture omits the extended-flag image with injected transfer usage"
    );
    assert!(
        zero_initialized_image && zero_initialized_memory,
        "capture omits the zero-initialized image layout or memory allocation flag"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "extended flags replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "extended flags replay is not clean:\n{replay}"
    );
}

#[test]
fn vulkan_remaining_extension_probes_capture_replays_hardware() {
    let cases = [
        ("vk_tensor_controls", false),
        ("vk_img_filter_linear_2d", true),
        ("vk_arm_performance_counters", false),
        ("vk_video_encode_rate_limited_quantization_map", true),
    ];
    let mut tested = 0;
    for (probe, compare) in cases {
        let directory = support::TempDir::new(&format!("vulkan-{probe}"));
        let registry = directory.path().join("registry");
        fs::create_dir_all(&registry).unwrap();
        let Some(target) = support::launch_or_skip(&registry, "vulkan", probe, probe, &[], &[])
        else {
            continue;
        };
        let capture_path = directory.path().join(format!("{probe}.godray"));
        let capture_arg = capture_path.to_string_lossy().into_owned();
        if !target.capture_or_skip(&capture_path, 1, 30) {
            continue;
        }
        drop(target);
        support::run_ok(&registry, &["validate", &capture_arg], probe);
        let capture = Capture::load_verified(&capture_path).unwrap();
        match probe {
            "vk_tensor_controls" => {
                let controlled = capture.objects.iter().any(|entry| match &entry.object {
                    Object::Tensor(tensor) => {
                        tensor.rolling_backing.is_some() && tensor.tiling != 0 && tensor.tiling != 1
                    }
                    _ => false,
                });
                assert!(
                    controlled,
                    "tensor controls capture omits the explicit tiling or rolling backing"
                );
            }
            "vk_arm_performance_counters" => {
                let mut found = false;
                for recording in capture.command_runs.keys() {
                    let mut stream = capture.command_stream(*recording).unwrap();
                    while let Some(command) = stream.next_command() {
                        if matches!(
                            command.unwrap().as_ref(),
                            Command::BeginRenderPass {
                                performance_counters: Some(_),
                                ..
                            }
                        ) {
                            found = true;
                        }
                    }
                }
                assert!(
                    found,
                    "performance counters by region capture omits the render pass begin info"
                );
            }
            "vk_video_encode_rate_limited_quantization_map" => {
                let device = &capture.devices[0];
                assert!(
                    device
                        .enabled_extensions
                        .iter()
                        .any(|name| name == "VK_NV_video_encode_rate_limited_quantization_map"),
                    "capture omits the rate limited quantization map extension"
                );
                assert!(
                    device.enabled_features.iter().any(|block| {
                        block.structure_type == 1_000_717_000 && block.values.first() == Some(&1)
                    }),
                    "capture omits the rate limited quantization map feature"
                );
            }
            _ => {
                assert!(
                    capture
                        .objects
                        .iter()
                        .any(|entry| matches!(entry.object, Object::Image(_))),
                    "{probe} capture omits its image object"
                );
            }
        }
        let arguments: Vec<&str> = if compare {
            vec!["replay", &capture_arg, "--validate"]
        } else {
            vec!["replay", &capture_arg, "--no-compare", "--validate"]
        };
        let replay = support::run_ok(&registry, &arguments, probe);
        assert!(
            replay.contains("validate active messages=0")
                && (!compare || replay.contains("compare identical")),
            "{probe} replay is not clean:\n{replay}"
        );
        tested += 1;
    }
    if tested == 0 {
        eprintln!("skipping remaining extension probes: no probe supported");
    }
}

#[test]
fn vulkan_video_encode_feedback2_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("vulkan-video-encode-feedback2");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "video-encode-feedback2",
        "vk_video_encode_feedback2",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("feedback2.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "video encode feedback2 validation",
    );
    let capture = Capture::load_verified(&capture_path).unwrap();
    let device = &capture.devices[0];
    assert!(
        device
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_KHR_video_encode_feedback2"),
        "capture omits the video encode feedback2 extension"
    );
    assert!(
        device
            .enabled_features
            .iter()
            .any(|block| block.structure_type == 1_000_598_000 && block.values.first() == Some(&1)),
        "capture omits the video encode feedback2 feature"
    );
    let pool = capture
        .objects
        .iter()
        .find_map(|entry| match &entry.object {
            Object::QueryPool(pool)
                if pool.kind == godray_model::vulkan::QueryKind::VideoEncodeFeedback =>
            {
                Some(pool)
            }
            _ => None,
        });
    let pool = pool.expect("capture omits the video encode feedback query pool");
    assert!(
        pool.video_encode_per_partition_feedback.is_some(),
        "capture omits the per-partition feedback configuration"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "video encode feedback2 replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "video encode feedback2 replay is not clean:\n{replay}"
    );
}

#[test]
fn vulkan_internally_synchronized_queues_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("vulkan-internally-synchronized-queues");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "internally-synchronized-queues",
        "vk_internally_synchronized_queues",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("sync-queues.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "internally synchronized queues validation",
    );
    let summary = support::run_ok(
        &registry,
        &["summary", &capture_arg],
        "internally synchronized queues summary",
    );
    assert!(
        summary.contains("INTERNALLY_SYNCHRONIZED_BIT_KHR"),
        "summary omits the internally synchronized queue flag:\n{summary}"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "internally synchronized queues replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "internally synchronized queues replay is not clean:\n{replay}"
    );
}

#[test]
fn vulkan_cluster_acceleration_structure_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("vulkan-cluster-acceleration-structure");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "cluster-probe",
        "vk_cluster_acceleration_structure",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("cluster.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "cluster acceleration structure validation",
    );
    let events = support::run_ok(&registry, &["events", &capture_arg], "cluster events");
    assert!(
        events.contains(
            "BuildClusterAccelerationStructure(build triangle cluster, implicit destinations)"
        ),
        "cluster capture omits its build event:\n{events}"
    );
    let acceleration = support::run_ok(
        &registry,
        &["acceleration", &capture_arg],
        "cluster acceleration structure query",
    );
    assert!(
        acceleration.contains("structures 1")
            && acceleration.contains("kind cluster")
            && acceleration.contains("primitives 1"),
        "cluster acceleration structure query omits the built cluster:\n{acceleration}"
    );
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "cluster audit");
    assert!(
        !audit.contains("severity=error") && !audit.contains("category=frame-warning"),
        "cluster capture audit reports false positives:\n{audit}"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "cluster acceleration structure replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "cluster acceleration structure replay is not clean:\n{replay}"
    );
}

#[test]
fn vulkan_dense_geometry_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("vulkan-dense-geometry");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "dense-geometry-probe",
        "vk_dense_geometry",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("dense-geometry.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "dense geometry validation",
    );
    let acceleration = support::run_ok(
        &registry,
        &["acceleration", &capture_arg],
        "dense geometry acceleration query",
    );
    assert!(
        acceleration.contains("structures 1") && acceleration.contains("primitives 4"),
        "dense geometry acceleration query omits the built structure:\n{acceleration}"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "dense geometry replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "dense geometry replay is not clean:\n{replay}"
    );
}

#[test]
fn direct3d12_agility_feature_probes_capture_replay_hardware() {
    let directory = support::TempDir::new("d3d12-agility-features");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let mut tested = 0usize;
    for probe in [
        "d3d12_sm610",
        "d3d12_debug_break",
        "d3d12_byte_offset",
        "d3d12_omm",
    ] {
        let Some(target) = support::launch_or_skip(&registry, "direct3d", probe, probe, &[], &[])
        else {
            continue;
        };
        let capture_path = directory.path().join(format!("{probe}.godray"));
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
            replay.contains("compare identical") && replay.contains("validation errors 0"),
            "{probe} replay is not clean:\n{replay}"
        );
        let audit = support::run_ok(
            &registry,
            &["audit", &capture_arg],
            &format!("{probe} capture audit"),
        );
        assert!(
            !audit.contains("severity=error") && !audit.contains("category=frame-warning"),
            "{probe} capture audit reports false positives:\n{audit}"
        );
        tested += 1;
    }
    if tested == 0 {
        eprintln!("skipping Direct3D 12 Agility feature hardware test: no probe supported");
    }
}

#[test]
fn vulkan_device_address_commands_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("vulkan-device-address-commands");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "device-address-commands",
        "vk_device_address_commands",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("device-address-commands.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "device address commands validation",
    );
    let events = support::run_ok(
        &registry,
        &["events", &capture_arg],
        "device address commands events",
    );
    for needle in [
        "UpdateMemory(",
        "FillMemory(",
        "CopyMemory(",
        "DrawIndexedIndirect(",
    ] {
        assert!(
            events.contains(needle),
            "device address commands capture omits {needle}:\n{events}"
        );
    }
    let audit = support::run_ok(
        &registry,
        &["audit", &capture_arg],
        "device address commands audit",
    );
    assert!(
        audit.contains("code=replay-capability-risk.device-address-commands"),
        "device address commands audit omits the capability risk:\n{audit}"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--validate"],
        "device address commands replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "device address commands replay is not clean:\n{replay}"
    );
}

#[test]
fn vulkan_unsized_uniform_buffer_probe_captures_replays_and_queries_hardware() {
    let directory = support::TempDir::new("vulkan-unsized-ubo");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "unsized-ubo",
        "vk_unsized_ubo",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("unsized-ubo.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "unsized uniform buffer validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg],
        "unsized uniform buffer replay",
    );
    assert!(
        replay.contains("compare identical"),
        "unsized uniform buffer replay is not clean:\n{replay}"
    );
    let reflection = support::run_ok(
        &registry,
        &["reflection", &capture_arg],
        "unsized uniform buffer reflection",
    );
    assert!(
        reflection.contains("name=ShaderUniformBufferUnsizedArrayEXT")
            && reflection.contains("path=values offset=16 size=0 type=float[] stride=4")
            && reflection.contains("name=params size=16"),
        "unsized uniform buffer reflection is incomplete:\n{reflection}"
    );
    let audit = support::run_ok(
        &registry,
        &["audit", &capture_arg],
        "unsized uniform buffer audit",
    );
    assert!(
        audit.contains("code=replay-capability-risk.shader-uniform-buffer-unsized-array"),
        "unsized uniform buffer audit omits the capability risk:\n{audit}"
    );
    let events = support::run_ok(
        &registry,
        &["events", &capture_arg],
        "unsized uniform buffer events",
    );
    let dispatch = event_id(&events, "dispatch")
        .unwrap_or_else(|| panic!("unsized uniform buffer capture omits the dispatch:\n{events}"));
    let constants = support::run_ok(
        &registry,
        &["constants", &capture_arg, dispatch, "--stage", "compute"],
        "unsized uniform buffer constants",
    );
    assert!(
        constants.contains("path=values offset=16 type=float[] value=[1.0,2.0,3.0,4.0]"),
        "unsized uniform buffer constants omit the runtime tail:\n{constants}"
    );
    let resources = support::run_ok(
        &registry,
        &["resources", &capture_arg],
        "unsized uniform buffer resources",
    );
    let output = resources
        .lines()
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            let id = fields.next()?;
            id.parse::<u32>().ok()?;
            (fields.next()? == "buffer" && line.contains("size=16B")).then(|| id.to_owned())
        })
        .unwrap_or_else(|| {
            panic!("unsized uniform buffer capture omits the output buffer:\n{resources}")
        });
    let rows = support::run_ok(
        &registry,
        &[
            "buffer",
            &capture_arg,
            "--resource",
            &output,
            "--format",
            "f32",
        ],
        "unsized uniform buffer output rows",
    );
    for (index, value) in ["2.0", "4.0", "6.0", "8.0"].into_iter().enumerate() {
        let row = format!("\n{index} {} {value}\n", index * 4);
        assert!(
            rows.contains(&row),
            "unsized uniform buffer output omits row {index}:\n{rows}"
        );
    }
    let trace = support::run_ok(
        &registry,
        &[
            "trace",
            &capture_arg,
            dispatch,
            "--stage",
            "compute",
            "--invocation",
            "0",
            "0",
            "0",
        ],
        "unsized uniform buffer trace",
    );
    assert!(
        trace.contains("trace pipeline") && trace.contains("=> 2"),
        "unsized uniform buffer trace is incomplete:\n{trace}"
    );
}

fn verify_vulkan_access_frame_batch(capture_path: &std::path::Path) -> usize {
    let mut capture = Capture::load_verified(capture_path).unwrap();
    let frame = capture
        .frames
        .iter()
        .copied()
        .next()
        .expect("Vulkan access capture holds a frame");
    capture
        .attach_content(capture_path, |candidate, _, _| candidate == frame)
        .unwrap();
    let model = godray_vulkan::frame::Frame::build(&capture, frame).unwrap();
    let batch = godray_vulkan::access::probe_frame(
        &capture,
        frame,
        &model,
        false,
        godray_vulkan::access::DEFAULT_CAPACITY,
    )
    .expect("Vulkan frame access batch");
    let first_event = model
        .events
        .iter()
        .find(|event| {
            matches!(
                event.kind,
                godray_vulkan::frame::EventKind::Draw | godray_vulkan::frame::EventKind::Dispatch
            )
        })
        .map(|event| event.id.raw())
        .expect("Vulkan capture holds a shader event");
    let selected = godray_vulkan::access::probe_frame_events(
        &capture,
        frame,
        &model,
        &[first_event],
        false,
        godray_vulkan::access::DEFAULT_CAPACITY,
    )
    .expect("Vulkan selected frame access batch");
    assert_eq!(selected.len(), 1, "selected access batch event count");
    assert_eq!(
        selected.get(&first_event),
        batch.get(&first_event),
        "selected access batch diverged for event {first_event}"
    );
    let mut events = 0usize;
    for event in &model.events {
        if !matches!(
            event.kind,
            godray_vulkan::frame::EventKind::Draw | godray_vulkan::frame::EventKind::Dispatch
        ) {
            continue;
        }
        events += 1;
        let single = godray_vulkan::access::probe(
            &capture,
            frame,
            event.id.raw(),
            false,
            godray_vulkan::access::DEFAULT_CAPACITY,
        )
        .expect("Vulkan single event access")
        .value
        .access;
        assert_eq!(
            batch.get(&event.id.raw()),
            Some(&single),
            "batched access diverged for event {}",
            event.id.raw()
        );
    }
    events
}

#[test]
fn vulkan_access_frame_batch_matches_single_hardware() {
    let directory = support::TempDir::new("vulkan-access-batch-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) =
        support::launch_or_skip(&registry, "vulkan", "vk-access", "vk_access", &[], &[])
    else {
        return;
    };
    let capture_path = directory.path().join("vk-access.godray");
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    assert_eq!(
        verify_vulkan_access_frame_batch(&capture_path),
        2,
        "vk_access probe dispatch events"
    );
}

#[test]
fn vulkan_graphics_access_frame_batch_matches_single_hardware() {
    let directory = support::TempDir::new("vulkan-graphics-access-batch-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) =
        support::launch_or_skip(&registry, "vulkan", "vk-state-access", "vk_state", &[], &[])
    else {
        return;
    };
    let capture_path = directory.path().join("vk-state.godray");
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    assert!(
        verify_vulkan_access_frame_batch(&capture_path) >= 6,
        "vk_state probe draw events"
    );
}

#[test]
fn vulkan_shader_object_access_frame_batch_matches_single_hardware() {
    let directory = support::TempDir::new("vulkan-shader-object-access-batch-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "vk-shader-object-access",
        "vk_shader_object_graphics",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("vk-shader-object.godray");
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    assert!(
        verify_vulkan_access_frame_batch(&capture_path) >= 4,
        "vk_shader_object_graphics probe draw events"
    );
}

#[test]
fn vulkan_access_frame_batch_chunks_large_captures_hardware() {
    let directory = support::TempDir::new("vulkan-access-batch-bulk");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "vulkan",
        "vk-access-bulk",
        "vk_state",
        &[],
        &[("GODRAY_PROBE_BULK_DRAWS", "520")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("vk-access-bulk.godray");
    if !target.capture_or_skip(&capture_path, 1, 30) {
        return;
    }
    drop(target);
    let mut capture = Capture::load_verified(&capture_path).unwrap();
    let frame = capture
        .frames
        .iter()
        .copied()
        .next()
        .expect("bulk Vulkan capture holds a frame");
    capture
        .attach_content(&capture_path, |candidate, _, _| candidate == frame)
        .unwrap();
    let model = godray_vulkan::frame::Frame::build(&capture, frame).unwrap();
    let batch = godray_vulkan::access::probe_frame(
        &capture,
        frame,
        &model,
        false,
        godray_vulkan::access::DEFAULT_CAPACITY,
    )
    .expect("bulk Vulkan frame access batch");
    let events: Vec<u32> = model
        .events
        .iter()
        .filter(|event| {
            matches!(
                event.kind,
                godray_vulkan::frame::EventKind::Draw | godray_vulkan::frame::EventKind::Dispatch
            )
        })
        .map(|event| event.id.raw())
        .collect();
    assert!(
        events.len() >= 526,
        "bulk vk_state capture holds 526 draw events, found {}",
        events.len()
    );
    for index in [0usize, 127, 128, 255, 256, 383, 384, 511, 512, 525] {
        let event = events[index];
        let single = godray_vulkan::access::probe(
            &capture,
            frame,
            event,
            false,
            godray_vulkan::access::DEFAULT_CAPACITY,
        )
        .expect("bulk Vulkan single access")
        .value
        .access;
        assert_eq!(
            batch.get(&event),
            Some(&single),
            "batched access diverged for event {event}"
        );
    }
}

#[test]
fn direct3d12_probes_capture_replay_and_query_hardware() {
    let directory = support::TempDir::new("d3d12-probes-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let mut tested = 0usize;
    for probe in ["d3d12_access", "d3d12_trace", "d3d12_write", "d3d12_query"] {
        let Some(target) = support::launch_or_skip(&registry, "direct3d", probe, probe, &[], &[])
        else {
            continue;
        };
        let capture_path = directory.path().join(format!("{probe}.godray"));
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
        if probe == "d3d12_access" {
            let events = support::run_ok(
                &registry,
                &["events", &capture_arg, "--find", "clear-uav"],
                "d3d12_access clear events",
            );
            assert!(
                events
                    .lines()
                    .filter(|line| line.contains("clear-uav-"))
                    .count()
                    >= 2,
                "d3d12_access capture omits clear UAV events:\n{events}"
            );
            let capture = godray_direct3d::d3d12::Capture::load(
                &capture_path,
                godray_format::Verification::Complete,
            )
            .expect("d3d12_access capture loads");
            let frame = *capture
                .frame_indices()
                .first()
                .expect("d3d12_access capture holds a frame");
            let frame_access =
                godray_direct3d::dynamic_access_frame(&capture, frame, true, 1 << 12)
                    .expect("d3d12_access frame dynamic access");
            let commands: Vec<_> = capture.frames[&frame].commands().collect();
            let dispatches: Vec<u32> = commands
                .iter()
                .enumerate()
                .filter(|(_, command)| matches!(command, md::Command::Dispatch { .. }))
                .map(|(index, _)| index as u32 + 1)
                .collect();
            assert_eq!(dispatches.len(), 3, "d3d12_access dispatch events");
            for &event in &dispatches {
                let single = godray_direct3d::dynamic_access(&capture, frame, event, true, 1 << 12)
                    .expect("d3d12_access single event dynamic access");
                assert_eq!(
                    frame_access.get(&event),
                    Some(&single),
                    "batched dynamic access diverged for event {event}"
                );
            }
            let selected = vec![dispatches[0], dispatches[2]];
            let subset = godray_direct3d::dynamic_access_frame_events(
                &capture,
                frame,
                &selected,
                true,
                1 << 12,
            )
            .expect("d3d12_access selected frame dynamic access");
            assert_eq!(
                subset.get(&dispatches[0]),
                frame_access.get(&dispatches[0]),
                "selected dynamic access diverged for event {}",
                dispatches[0]
            );
            assert_eq!(
                subset.get(&dispatches[2]),
                frame_access.get(&dispatches[2]),
                "selected dynamic access diverged for event {}",
                dispatches[2]
            );
            assert!(
                !subset.contains_key(&dispatches[1]),
                "selected dynamic access kept unrequested event {}",
                dispatches[1]
            );
        }
        for attempt in 0..2 {
            let replay = support::run_ok(
                &registry,
                &["replay", &capture_arg, "--validate"],
                &format!("{probe} replay {attempt}"),
            );
            assert!(
                replay.contains("compare identical") && replay.contains("validation errors 0"),
                "{probe} replay {attempt} is not clean:\n{replay}"
            );
        }
        tested += 1;
    }
    if tested == 0 {
        eprintln!("skipping Direct3D 12 probe hardware test: no probe supported");
    }
}

fn capture_d3d11_probe(
    registry: &std::path::Path,
    name: &str,
    probe: &str,
    environment: &[(&str, &str)],
    frames: u32,
    capture: &std::path::Path,
) -> bool {
    let Some(target) = support::launch_or_skip(registry, "direct3d", name, probe, &[], environment)
    else {
        return false;
    };
    let captured = target.capture_or_skip(capture, frames, 30);
    drop(target);
    captured
}

fn capture_d3d11_ready_probe(
    registry: &std::path::Path,
    name: &str,
    probe: &str,
    frames: u32,
    capture: &std::path::Path,
) -> bool {
    let Some(target) = support::launch_or_skip(registry, "direct3d", name, probe, &[], &[]) else {
        return false;
    };
    let log = registry.join(name).join("output.log");
    let ready = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if fs::read_to_string(&log).is_ok_and(|text| text.contains("probe ready")) {
            break;
        }
        if std::time::Instant::now() >= ready {
            panic!(
                "{name} probe never became ready:\n{}",
                fs::read_to_string(&log).unwrap_or_default()
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let captured = target.capture_or_skip(capture, frames, 30);
    drop(target);
    captured
}

fn d3d11_replay_clean(
    registry: &std::path::Path,
    capture: &std::path::Path,
    label: &str,
) -> String {
    let capture = capture.to_string_lossy().into_owned();
    let replay = support::run_ok(registry, &["replay", &capture, "--validate"], label);
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "{label} is not clean:\n{replay}"
    );
    replay
}

fn d3d11_last_draw_event(registry: &std::path::Path, capture: &std::path::Path) -> u32 {
    let capture = capture.to_string_lossy().into_owned();
    let listing = support::run_ok(registry, &["events", &capture, "--draws"], "draw events");
    listing
        .lines()
        .rev()
        .find_map(|line| {
            let rest = line.strip_prefix("event ")?;
            let id = rest.split_whitespace().next()?;
            let label = line.split(" label=").nth(1)?.trim_matches('"');
            (label.to_ascii_lowercase().starts_with("draw") || line.contains("kind=execute"))
                .then(|| id.parse::<u32>().ok())?
        })
        .unwrap_or_else(|| panic!("capture omits draw events:\n{listing}"))
}

#[test]
fn direct3d11_access_and_trace_probes_capture_replay_and_query_hardware() {
    let directory = support::TempDir::new("d3d11-access-trace-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();

    let access_capture = directory.path().join("access.godray");
    if capture_d3d11_probe(
        &registry,
        "d3d11-access",
        "d3d11_access",
        &[],
        1,
        &access_capture,
    ) {
        let capture_arg = access_capture.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            "access capture validation",
        );
        d3d11_replay_clean(&registry, &access_capture, "access replay");
        let memory = support::run_ok(&registry, &["memory", &capture_arg], "access memory");
        let header = memory.lines().next().unwrap_or_default();
        assert!(
            header.starts_with("memory frame=")
                && !header.contains("resources=0 ")
                && !header.contains("bytes=0B"),
            "memory omits captured Direct3D 11 resources:\n{memory}"
        );
        let audit = support::run_ok(&registry, &["audit", &capture_arg], "access audit");
        assert!(
            !audit.contains("category=sync") && !audit.contains("severity=error"),
            "access capture raised false findings:\n{audit}"
        );

        let capture = godray_direct3d::d3d11::Capture::load(
            &access_capture,
            godray_format::Verification::Complete,
        )
        .expect("access capture loads");
        let frame = capture
            .frame_indices()
            .into_iter()
            .next()
            .expect("access capture holds a frame");
        let commands = &capture.frames[&frame].commands;
        let dispatches: Vec<u32> = commands
            .iter()
            .enumerate()
            .filter(|(_, command)| matches!(command, md11::Command::Dispatch { .. }))
            .map(|(index, _)| index as u32 + 1)
            .collect();
        assert_eq!(dispatches.len(), 2, "probe dispatch events: {dispatches:?}");
        let first = dispatches[0];
        let second = dispatches[1];

        let first_access = godray_direct3d::dynamic_access_d3d11(&capture, frame, first, true)
            .expect("first dispatch dynamic access");
        let first_stage = first_access
            .stage(godray_shader::ShaderStage::Compute)
            .expect("first dispatch compute stage");
        assert!(
            first_stage.complete(),
            "first dispatch trace is incomplete: {first_stage:?}"
        );
        let read = godray_shader::access::BindingAccess::from_bools(true, false);
        let write = godray_shader::access::BindingAccess::from_bools(false, true);
        let constant = |register| {
            godray_shader::access::Binding::new(
                godray_shader::access::BindingClass::ConstantBuffer,
                0,
                register,
            )
        };
        let resource = |register| {
            godray_shader::access::Binding::new(
                godray_shader::access::BindingClass::ShaderResource,
                0,
                register,
            )
        };
        let uav = |register| {
            godray_shader::access::Binding::new(
                godray_shader::access::BindingClass::UnorderedAccess,
                0,
                register,
            )
        };
        assert_eq!(first_stage.binding_access(constant(0), 0), Some(read));
        assert_eq!(first_stage.binding_access(constant(1), 0), Some(read));
        assert_eq!(first_stage.binding_access(constant(2), 0), None);
        assert_eq!(first_stage.binding_access(resource(0), 0), Some(read));
        assert_eq!(first_stage.binding_access(resource(1), 0), None);
        assert_eq!(first_stage.binding_access(uav(0), 0), None);
        assert_eq!(first_stage.binding_access(uav(1), 0), Some(write));

        let second_access = godray_direct3d::dynamic_access_d3d11(&capture, frame, second, true)
            .expect("second dispatch dynamic access");
        let second_stage = second_access
            .stage(godray_shader::ShaderStage::Compute)
            .expect("second dispatch compute stage");
        assert!(
            second_stage.complete(),
            "second dispatch trace is incomplete: {second_stage:?}"
        );
        assert_eq!(second_stage.binding_access(constant(0), 0), None);
        assert_eq!(second_stage.binding_access(constant(1), 0), Some(read));
        assert_eq!(second_stage.binding_access(constant(2), 0), Some(read));
        assert_eq!(second_stage.binding_access(resource(0), 0), None);
        assert_eq!(second_stage.binding_access(resource(1), 0), Some(read));
        assert_eq!(second_stage.binding_access(uav(0), 0), Some(write));
        assert_eq!(second_stage.binding_access(uav(1), 0), Some(write));

        let frame_access = godray_direct3d::dynamic_access_frame_d3d11(&capture, frame, true)
            .expect("frame dynamic access");
        assert_eq!(
            frame_access.get(&first),
            Some(&first_access),
            "batched dynamic access diverged for event {first}"
        );
        assert_eq!(
            frame_access.get(&second),
            Some(&second_access),
            "batched dynamic access diverged for event {second}"
        );
        let selected =
            godray_direct3d::dynamic_access_frame_events_d3d11(&capture, frame, &[second], true)
                .expect("selected dynamic access");
        assert_eq!(
            selected.get(&second),
            Some(&second_access),
            "selected dynamic access diverged for event {second}"
        );
        assert!(
            !selected.contains_key(&first),
            "selected dynamic access kept unrequested event {first}"
        );

        let textures: Vec<ObjectId> = capture
            .resources
            .values()
            .filter(|resource| {
                matches!(
                    &resource.resource.kind,
                    md11::ResourceKind::Texture2D(desc)
                        if desc.width == 2 && desc.height == 2 && desc.bind_flags == 8
                )
            })
            .map(|resource| resource.id)
            .collect();
        assert_eq!(textures.len(), 2, "input textures: {textures:?}");
        let input1 = textures[1];
        let target0 = capture
            .resources
            .values()
            .find(|resource| {
                matches!(
                    &resource.resource.kind,
                    md11::ResourceKind::Texture2D(desc)
                        if desc.width == 2 && desc.height == 2 && desc.bind_flags & 0x80 != 0
                )
            })
            .map(|resource| resource.id)
            .expect("capture holds the access target texture");
        let frame_arg = frame.to_string();
        let first_arg = first.to_string();
        let second_arg = second.to_string();
        let input_arg = input1.raw().to_string();

        let usage_dynamic = support::run_ok(
            &registry,
            &[
                "usage",
                &capture_arg,
                &input_arg,
                "--frame",
                &frame_arg,
                "--dynamic",
            ],
            "dynamic usage",
        );
        assert!(
            usage_dynamic.lines().any(|line| {
                line.starts_with(&format!("{second} read"))
                    && line.contains("elements=compute:0:1:0=read")
            }),
            "dynamic usage misses the executed resource access:\n{usage_dynamic}"
        );
        assert!(
            !usage_dynamic
                .lines()
                .any(|line| line.starts_with(&format!("{first} "))),
            "dynamic usage kept the unexecuted branch access:\n{usage_dynamic}"
        );
        let usage_static = support::run_ok(
            &registry,
            &["usage", &capture_arg, &input_arg, "--frame", &frame_arg],
            "static usage",
        );
        assert!(
            usage_static
                .lines()
                .any(|line| line.starts_with(&format!("{first} read")))
                && usage_static
                    .lines()
                    .any(|line| line.starts_with(&format!("{second} read"))),
            "static usage should keep the conservative branch edge:\n{usage_static}"
        );
        let constants = support::run_ok(
            &registry,
            &[
                "constants",
                &capture_arg,
                &second_arg,
                "--frame",
                &frame_arg,
                "--dynamic",
            ],
            "dynamic constants",
        );
        let constant_line = |name: &str| {
            constants
                .lines()
                .find(|line| {
                    line.starts_with("constant ")
                        && line.contains("stage=compute")
                        && line.contains(&format!("name={name}"))
                })
                .unwrap_or_else(|| panic!("dynamic constants miss {name}:\n{constants}"))
        };
        assert!(
            constant_line("Params").contains("access=unused"),
            "{constants}"
        );
        assert!(
            constant_line("Control").contains("access=read"),
            "{constants}"
        );
        assert!(
            constant_line("Extra").contains("access=read"),
            "{constants}"
        );
        assert!(
            constants
                .lines()
                .any(|line| line == "element stage=compute set=0 binding=1 element=0 access=read"),
            "dynamic constants miss the executed binding 1:\n{constants}"
        );
        assert!(
            !constants.lines().any(|line| {
                line.starts_with("element ")
                    && line.contains("stage=compute")
                    && line.contains("set=0 binding=0 ")
            }),
            "dynamic constants kept the unexecuted binding:\n{constants}"
        );
        let target_arg = target0.raw().to_string();
        let history_dynamic = support::run_ok(
            &registry,
            &[
                "history",
                &capture_arg,
                "0",
                "0",
                "--resource",
                &target_arg,
                "--frame",
                &frame_arg,
                "--dynamic",
            ],
            "dynamic history",
        );
        assert!(
            history_dynamic
                .lines()
                .any(|line| line.starts_with("mip=") && line.contains("writers=1"))
                && history_dynamic.lines().any(|line| {
                    line.starts_with(&format!("event {second} "))
                        && line.contains("elements=compute:0:0:0=write")
                }),
            "dynamic history misses the executed writer:\n{history_dynamic}"
        );
        let history_static = support::run_ok(
            &registry,
            &[
                "history",
                &capture_arg,
                "0",
                "0",
                "--resource",
                &target_arg,
                "--frame",
                &frame_arg,
            ],
            "static history",
        );
        assert!(
            history_static
                .lines()
                .any(|line| line.starts_with("mip=") && line.contains("writers=2")),
            "static history keeps both conservative branch writers:\n{history_static}"
        );
        let flow = support::run_ok(
            &registry,
            &[
                "flow",
                &capture_arg,
                &first_arg,
                "--frame",
                &frame_arg,
                "--dynamic",
            ],
            "dynamic flow",
        );
        assert!(
            flow.lines()
                .any(|line| line.starts_with(&format!("flow frame={frame} event={first} "))),
            "dynamic flow misses its header:\n{flow}"
        );
    }

    let trace_capture = directory.path().join("trace.godray");
    if capture_d3d11_probe(
        &registry,
        "d3d11-trace",
        "d3d11_trace",
        &[],
        1,
        &trace_capture,
    ) {
        let capture_arg = trace_capture.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            "trace capture validation",
        );
        d3d11_replay_clean(&registry, &trace_capture, "trace replay");
        let events = support::run_ok(&registry, &["events", &capture_arg], "trace events");
        let event = event_id(&events, "dispatch")
            .unwrap_or_else(|| panic!("trace capture omits the dispatch event:\n{events}"));
        let report_path = directory.path().join("workgroup-trace.json");
        let report_arg = report_path.to_string_lossy().into_owned();
        let note = support::run_ok(
            &registry,
            &[
                "trace",
                &capture_arg,
                event,
                "--stage",
                "compute",
                "--workgroup",
                "0",
                "0",
                "0",
                "--out",
                &report_arg,
                "--force",
            ],
            "Direct3D 11 workgroup trace export",
        );
        assert!(note.contains("wrote "), "{note}");
        let trace_json = fs::read_to_string(&report_path).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&trace_json).unwrap();
        assert_eq!(parsed["stage"], "compute");
        assert_eq!(parsed["workgroup"], serde_json::json!([0, 0, 0]));
        assert!(parsed.get("invocation").is_none(), "{trace_json}");
        let simulation = &parsed["simulation"];
        let invocations: Vec<u64> = simulation["invocations"]
            .as_array()
            .expect("simulation invocations")
            .iter()
            .map(|value| value.as_u64().unwrap())
            .collect();
        assert_eq!(invocations, (0..32).collect::<Vec<_>>(), "{trace_json}");
        assert_eq!(simulation["consistent"], true, "{trace_json}");
        let phases = simulation["phases"].as_array().unwrap();
        assert!(phases.len() >= 2, "{trace_json}");
        let barrier_total: usize = phases
            .iter()
            .map(|phase| phase["barriers"].as_array().unwrap().len())
            .sum();
        assert_eq!(barrier_total, 64, "{trace_json}");
        let records = parsed["records"].as_array().unwrap();
        let mut shared_stores = 0usize;
        let mut shared_reads = 0usize;
        let mut shared_atomics = 0usize;
        let mut barriers = 0usize;
        let mut saw_invocation = std::collections::BTreeSet::new();
        for record in records {
            let invocation = record["invocation"].as_u64().expect("record invocation");
            saw_invocation.insert(invocation);
            if record["memory"] == "workgroup" {
                match record["access"].as_str() {
                    Some("write") => {
                        shared_stores += 1;
                        let values = record["values"].as_array().unwrap();
                        assert_eq!(values.len(), 1, "{record}");
                        assert_eq!(
                            values[0].as_u64().unwrap(),
                            invocation + 1,
                            "shared store value must belong to its invocation: {record}"
                        );
                    }
                    Some("read") => shared_reads += 1,
                    Some("atomic") => shared_atomics += 1,
                    _ => {}
                }
            }
            if record["barrier"] == "control" {
                barriers += 1;
            }
        }
        assert_eq!(saw_invocation.len(), 32, "every invocation must be traced");
        assert_eq!(shared_stores, 32);
        assert_eq!(shared_reads, 33);
        assert_eq!(shared_atomics, 32);
        assert_eq!(barriers, 64);
        let trace_text = support::run_ok(
            &registry,
            &[
                "trace",
                &capture_arg,
                event,
                "--stage",
                "compute",
                "--workgroup",
                "0",
                "0",
                "0",
            ],
            "Direct3D 11 workgroup trace text",
        );
        let header = trace_text.lines().next().unwrap();
        assert!(
            header.contains("scope workgroup=0,0,0 invocations 32") && header.contains("phases "),
            "{header}"
        );
        assert!(trace_text.contains("barrier control"), "{trace_text}");
    }
}

fn d3d11_stage_names(output: &str) -> Vec<&str> {
    output
        .lines()
        .filter_map(|line| {
            let mut tokens = line.split_whitespace();
            (tokens.next()? == "stage").then(|| tokens.next())?
        })
        .collect()
}

#[test]
fn direct3d11_geometry_probe_modes_export_query_and_replay_hardware() {
    let directory = support::TempDir::new("d3d11-geometry-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();

    for (mode, instances, expected_stages, expected_topology, expected_primitives) in [
        ("vertex", 3u32, vec!["vertex"], "triangle-list", 2u64),
        ("strip", 2, vec!["vertex"], "triangle-strip", 7),
        ("indirect", 2, vec!["vertex"], "triangle-list", 3),
        (
            "geometry",
            2,
            vec!["vertex", "geometry"],
            "triangle-list",
            2,
        ),
        (
            "tess",
            2,
            vec!["vertex", "tessellation-control", "tessellation-evaluation"],
            "patch-list",
            128,
        ),
        (
            "tess_geometry",
            2,
            vec![
                "vertex",
                "tessellation-control",
                "tessellation-evaluation",
                "geometry",
            ],
            "patch-list",
            128,
        ),
    ] {
        let name = format!("geometry-{mode}");
        let instances_text = instances.to_string();
        let environment = [
            ("GODRAY_PROBE_MODE", mode),
            ("GODRAY_PROBE_INSTANCES", instances_text.as_str()),
        ];
        let capture_path = directory.path().join(format!("{mode}.godray"));
        if !capture_d3d11_probe(
            &registry,
            &name,
            "d3d11_geometry",
            &environment,
            1,
            &capture_path,
        ) {
            continue;
        }
        let capture_arg = capture_path.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            &format!("{mode} capture validation"),
        );
        d3d11_replay_clean(&registry, &capture_path, &format!("{mode} replay"));
        let event = d3d11_last_draw_event(&registry, &capture_path);
        let event_arg = event.to_string();
        let listing = support::run_ok(
            &registry,
            &["geometry", &capture_arg, &event_arg],
            &format!("{mode} geometry listing"),
        );
        assert!(
            listing.contains(&format!("mesh topology={expected_topology}")),
            "{mode} geometry lacks the mesh summary:\n{listing}"
        );
        assert_eq!(
            d3d11_stage_names(&listing),
            expected_stages,
            "{mode} geometry stages:\n{listing}"
        );
        let out = directory.path().join(format!("{mode}.obj"));
        let out_arg = out.to_string_lossy().into_owned();
        let export = support::run_ok(
            &registry,
            &[
                "geometry",
                &capture_arg,
                &event_arg,
                "--instance",
                "0",
                "--out",
                &out_arg,
                "--force",
            ],
            &format!("{mode} geometry export"),
        );
        assert!(
            export.contains(&format!("primitives={expected_primitives}")),
            "{mode} geometry export count:\n{export}"
        );
        let obj = fs::read_to_string(&out).expect("geometry OBJ was written");
        assert!(obj.contains("v "), "{mode} geometry OBJ has no vertices");
        if mode == "tess" {
            assert!(
                export.contains("vertices=384") && export.contains("stage=tessellation-evaluation"),
                "tessellation mesh export:\n{export}"
            );
            let cage = directory.path().join("tess-cage.obj");
            let cage_arg = cage.to_string_lossy().into_owned();
            let cage_export = support::run_ok(
                &registry,
                &[
                    "geometry",
                    &capture_arg,
                    &event_arg,
                    "--stage",
                    "tessellation-control",
                    "--out",
                    &cage_arg,
                    "--force",
                ],
                "tessellation cage export",
            );
            assert!(
                cage_export.contains("vertices=16")
                    && cage_export.contains("primitives=16")
                    && cage_export.contains("cage")
                    && cage_export.contains("stage=tessellation-control"),
                "tessellation cage export:\n{cage_export}"
            );
        }
        if mode == "geometry" {
            assert!(
                export.contains("stage=geometry"),
                "geometry stage export:\n{export}"
            );
        }
        if mode == "tess_geometry" {
            assert!(
                export.contains("stage=geometry") && export.contains("vertices=384"),
                "tessellation geometry export:\n{export}"
            );
        }
        if mode == "tess_geometry" {
            let stage_out = directory.path().join("tess-geometry-stage.obj");
            let stage_out_arg = stage_out.to_string_lossy().into_owned();
            let stage_export = support::run_ok(
                &registry,
                &[
                    "geometry",
                    &capture_arg,
                    &event_arg,
                    "--stage",
                    "geometry",
                    "--out",
                    &stage_out_arg,
                    "--force",
                ],
                "tessellation geometry stage export",
            );
            assert!(
                stage_export.contains("stage=geometry") && stage_export.contains("primitives=128"),
                "tessellation geometry stage export:\n{stage_export}"
            );
        }
    }

    for mode in ["command_list", "command_list_restore", "draw_auto"] {
        let name = format!("geometry-{mode}");
        let environment = [("GODRAY_PROBE_MODE", mode)];
        let capture_path = directory.path().join(format!("{mode}.godray"));
        if !capture_d3d11_probe(
            &registry,
            &name,
            "d3d11_geometry",
            &environment,
            1,
            &capture_path,
        ) {
            continue;
        }
        let capture_arg = capture_path.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            &format!("{mode} capture validation"),
        );
        if mode == "draw_auto" {
            let replay = support::run_ok(&registry, &["replay", &capture_arg], "draw-auto replay");
            assert!(
                replay.contains("compare identical"),
                "draw-auto replay differs:\n{replay}"
            );
        } else {
            d3d11_replay_clean(&registry, &capture_path, &format!("{mode} replay"));
        }
        let events = support::run_ok(
            &registry,
            &["events", &capture_arg],
            &format!("{mode} events"),
        );
        if mode.starts_with("command_list") {
            assert!(
                events
                    .lines()
                    .any(|line| line.contains("kind=marker")
                        && line.contains("execute-command-list #")),
                "command list hierarchy marker is missing:\n{events}"
            );
            assert_eq!(
                events
                    .lines()
                    .filter(|line| line.contains("kind=draw depth=1"))
                    .count(),
                2,
                "command list draws are not nested:\n{events}"
            );
            let draws = support::run_ok(
                &registry,
                &["events", &capture_arg, "--draws"],
                &format!("{mode} draw events"),
            );
            assert_eq!(
                draws
                    .lines()
                    .filter(|line| line.contains("kind=draw") && line.contains("depth=1"))
                    .count(),
                2,
                "{mode} draw filter omits the nested draws:\n{draws}"
            );
            assert!(
                !draws.contains("execute-command-list"),
                "{mode} draw filter keeps the hierarchy marker:\n{draws}"
            );
            let kind_draw = support::run_ok(
                &registry,
                &["events", &capture_arg, "--kind", "draw"],
                &format!("{mode} kind draw filter"),
            );
            assert_eq!(
                kind_draw
                    .lines()
                    .filter(|line| line.contains("kind=draw") && line.contains("depth=1"))
                    .count(),
                2,
                "{mode} --kind draw omits the nested draws:\n{kind_draw}"
            );
        } else {
            assert!(
                events.lines().any(|line| line.contains("draw")),
                "{mode} events omit the draw-bearing event:\n{events}"
            );
        }
        let event = d3d11_last_draw_event(&registry, &capture_path);
        if mode == "draw_auto" {
            let listing = support::run_ok(
                &registry,
                &["geometry", &capture_arg, &event.to_string()],
                "draw-auto geometry listing",
            );
            assert!(
                listing.contains("draw-auto"),
                "draw-auto geometry listing omits the DrawAuto event:\n{listing}"
            );
        }
        let out = directory.path().join(format!("{mode}.obj"));
        let out_arg = out.to_string_lossy().into_owned();
        let export = support::run_ok(
            &registry,
            &[
                "geometry",
                &capture_arg,
                &event.to_string(),
                "--instance",
                "0",
                "--out",
                &out_arg,
                "--force",
            ],
            &format!("{mode} geometry export"),
        );
        assert!(
            export.contains("vertices=6") && export.contains("primitives=2"),
            "{mode} geometry export counts:\n{export}"
        );
    }

    let markers_path = directory.path().join("markers.godray");
    let markers_env = [
        ("GODRAY_PROBE_MODE", "markers"),
        ("GODRAY_PROBE_INSTANCES", "1"),
    ];
    if capture_d3d11_probe(
        &registry,
        "geometry-markers",
        "d3d11_geometry",
        &markers_env,
        1,
        &markers_path,
    ) {
        let capture_arg = markers_path.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            "markers capture validation",
        );
        d3d11_replay_clean(&registry, &markers_path, "markers replay");
        let events = support::run_ok(&registry, &["events", &capture_arg], "marker events");
        for expected in [
            "begin-event",
            "frame pass",
            "marker",
            "before draw",
            "after draw",
            "end-event",
            "draw-instanced",
        ] {
            assert!(
                events.contains(expected),
                "marker events miss {expected:?}:\n{events}"
            );
        }
        let draws = support::run_ok(
            &registry,
            &["events", &capture_arg, "--draws"],
            "marker draw events",
        );
        assert!(
            draws.contains("draw-instanced")
                && !draws.contains("begin-event")
                && !draws.contains("kind=marker"),
            "marker --draws filter:\n{draws}"
        );
    }
}

#[test]
fn direct3d11_shader_messages_probe_capture_replay_hardware() {
    let directory = support::TempDir::new("d3d11-messages-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    for (mode, kind, expected_stage, expected) in [
        (
            "message",
            "draw",
            "fragment",
            vec!["pixel ", "count=7", "truncated 1"],
        ),
        (
            "message_compute",
            "dispatch",
            "compute",
            vec!["dxbc compute 0,0,0", "dxbc compute 1,0,0", "truncated 0"],
        ),
    ] {
        let name = format!("message-{mode}");
        let environment = [
            ("GODRAY_PROBE_MODE", mode),
            ("GODRAY_PROBE_INSTANCES", "1"),
            ("GODRAY_PROBE_DEBUG_LAYER", "1"),
        ];
        let capture_path = directory.path().join(format!("{mode}.godray"));
        if !capture_d3d11_probe(
            &registry,
            &name,
            "d3d11_geometry",
            &environment,
            1,
            &capture_path,
        ) {
            continue;
        }
        let capture_arg = capture_path.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            &format!("{mode} capture validation"),
        );
        d3d11_replay_clean(&registry, &capture_path, &format!("{mode} replay"));
        let events = support::run_ok(
            &registry,
            &["events", &capture_arg],
            &format!("{mode} events"),
        );
        let event = event_id(&events, kind)
            .unwrap_or_else(|| panic!("{mode} capture omits its {kind} event:\n{events}"));
        let messages = support::run_ok(
            &registry,
            &[
                "messages",
                &capture_arg,
                event,
                "--stage",
                expected_stage,
                "--limit",
                "64",
                "--validate",
            ],
            &format!("{mode} shader messages"),
        );
        assert!(
            messages.contains("sites=1") && messages.contains("capacity=64"),
            "{mode} messages header:\n{messages}"
        );
        for needle in expected {
            assert!(
                messages.contains(needle),
                "{mode} messages omit {needle:?}:\n{messages}"
            );
        }
    }
}

const D3D11_BACKGROUND: [u8; 4] = [26, 51, 77, 255];
const D3D11_BLUE: [u8; 4] = [51, 77, 230, 255];
const D3D11_GREEN: [u8; 4] = [51, 230, 77, 255];
const D3D11_RED: [u8; 4] = [230, 51, 51, 255];
const D3D11_BLENDED: [u8; 4] = [77, 57, 134, 255];
const D3D11_UNBLENDED: [u8; 4] = [128, 64, 191, 128];
const D3D11_WRITE_COLOR: [u8; 4] = [204, 153, 102, 255];
const D3D11_WRITE_RED: [u8; 4] = [204, 51, 77, 255];
const D3D11_WRITE_RED_GREEN: [u8; 4] = [204, 153, 77, 255];
const D3D11_A2C_BLENDED: [u8; 4] = [52, 54, 106, 255];
const D3D11_ONE_SAMPLE_BLENDED: [u8; 4] = [39, 53, 91, 255];
const D3D11_SLOT_RED_MASK: [u8; 4] = [77, 51, 77, 255];

fn d3d11_pixel(bytes: &[u8], x: u32, y: u32) -> [i32; 4] {
    assert_eq!(bytes.len(), 64 * 64 * 4);
    let index = ((y * 64 + x) * 4) as usize;
    [
        i32::from(bytes[index]),
        i32::from(bytes[index + 1]),
        i32::from(bytes[index + 2]),
        i32::from(bytes[index + 3]),
    ]
}

fn assert_d3d11_pixel(bytes: &[u8], x: u32, y: u32, expected: [u8; 4], label: &str) {
    let values = d3d11_pixel(bytes, x, y);
    for (channel, (value, target)) in values.iter().zip(expected.iter()).enumerate() {
        assert!(
            (value - i32::from(*target)).abs() <= 3,
            "{label}: pixel ({x},{y}) channel {channel} is {value}, expected {target} (all {values:?})"
        );
    }
}

fn d3d11_replay_state(
    registry: &std::path::Path,
    capture: &std::path::Path,
    out: &std::path::Path,
    states: &[&str],
    label: &str,
) -> String {
    let capture = capture.to_string_lossy().into_owned();
    let out = out.to_string_lossy().into_owned();
    let mut arguments = vec![
        "replay".to_owned(),
        capture,
        "--out".to_owned(),
        out,
        "--force".to_owned(),
        "--validate".to_owned(),
    ];
    arguments.extend(states.iter().map(|state| format!("--state={state}")));
    let refs: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let text = support::run_ok(registry, &refs, label);
    assert!(
        text.contains("validation errors 0")
            && (states.is_empty() && text.contains("compare identical")
                || !states.is_empty() && !text.contains("compare differs")),
        "{label} is not clean:\n{text}"
    );
    for state in states {
        let key = state.split_once('=').expect("state spec has a key").0;
        assert!(
            text.contains(&format!("override state {key}=")),
            "{label} report omits override state {key}:\n{text}"
        );
    }
    text
}

#[test]
fn direct3d11_state_probe_overrides_state_diff_and_msaa_hardware() {
    let directory = support::TempDir::new("d3d11-state-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let capture_path = directory.path().join("state.godray");
    if !capture_d3d11_probe(
        &registry,
        "d3d11-state",
        "d3d11_state",
        &[],
        1,
        &capture_path,
    ) {
        return;
    }
    let capture_arg = capture_path.to_string_lossy().into_owned();
    support::run_ok(&registry, &["validate", &capture_arg], "state validation");
    let baseline_path = directory.path().join("baseline.raw");
    let baseline_text = d3d11_replay_state(
        &registry,
        &capture_path,
        &baseline_path,
        &[],
        "state baseline replay",
    );
    assert!(baseline_text.contains("compare identical"));
    let baseline = fs::read(&baseline_path).expect("baseline raw image written");
    assert_d3d11_pixel(&baseline, 16, 16, D3D11_BLUE, "baseline depth");
    assert_d3d11_pixel(&baseline, 48, 16, D3D11_GREEN, "baseline cull");
    assert_d3d11_pixel(&baseline, 16, 48, D3D11_BLENDED, "baseline blend");
    assert_d3d11_pixel(&baseline, 48, 48, D3D11_WRITE_COLOR, "baseline write mask");

    let check = |name: &str, states: &[&str], samples: &[(u32, u32, [u8; 4], &str)]| {
        let path = directory.path().join(format!("{name}.raw"));
        d3d11_replay_state(&registry, &capture_path, &path, states, name);
        let bytes = fs::read(&path).expect("override raw image written");
        for (x, y, expected, label) in samples {
            assert_d3d11_pixel(&bytes, *x, *y, *expected, &format!("{name} {label}"));
        }
    };
    check(
        "depth-write-off",
        &["depth-write=off"],
        &[(16, 16, D3D11_GREEN, "depth quadrant")],
    );
    check(
        "depth-test-off",
        &["depth-test=off"],
        &[(16, 16, D3D11_GREEN, "depth quadrant")],
    );
    check(
        "depth-compare-greater",
        &["depth-compare=greater"],
        &[(16, 16, D3D11_BACKGROUND, "depth quadrant")],
    );
    check(
        "cull-front",
        &["cull=front"],
        &[(48, 16, D3D11_RED, "cull quadrant")],
    );
    check(
        "cull-none",
        &["cull=none"],
        &[(48, 16, D3D11_GREEN, "cull quadrant")],
    );
    check(
        "blend-off",
        &["blend=off"],
        &[(16, 48, D3D11_UNBLENDED, "blend quadrant")],
    );
    check(
        "write-mask-red",
        &["write-mask=r"],
        &[(48, 48, D3D11_WRITE_RED, "write mask quadrant")],
    );
    check(
        "write-mask-rg",
        &["write-mask=rg"],
        &[(48, 48, D3D11_WRITE_RED_GREEN, "write mask quadrant")],
    );
    check(
        "viewport-small",
        &["viewport=0,0,16,16"],
        &[
            (8, 8, D3D11_BLUE, "inside viewport"),
            (24, 24, D3D11_BACKGROUND, "outside viewport"),
        ],
    );
    check(
        "scissor-small",
        &["scissor=0,0,16,16"],
        &[
            (8, 8, D3D11_BLUE, "inside scissor"),
            (24, 24, D3D11_BACKGROUND, "outside scissor"),
        ],
    );
    check(
        "front-face-ccw",
        &["front-face=ccw"],
        &[(48, 16, D3D11_RED, "cull quadrant")],
    );
    check(
        "fill-mode-wireframe",
        &["fill-mode=wireframe"],
        &[(16, 16, D3D11_BACKGROUND, "depth quadrant")],
    );
    check(
        "depth-bias-positive",
        &["depth-bias=1000000000,0,0"],
        &[(16, 16, D3D11_BACKGROUND, "depth quadrant")],
    );
    check(
        "blend-one-zero",
        &["blend-src-color=one", "blend-dst-color=zero"],
        &[(16, 48, [128, 64, 191, 255], "blend quadrant")],
    );
    check(
        "sample-mask-zero",
        &["sample-mask=0xfffffffe"],
        &[
            (16, 16, D3D11_BACKGROUND, "depth quadrant"),
            (48, 16, D3D11_BACKGROUND, "cull quadrant"),
            (16, 48, D3D11_BACKGROUND, "blend quadrant"),
            (48, 48, D3D11_BACKGROUND, "write mask quadrant"),
        ],
    );
    check(
        "stencil-read-mask-zero",
        &[
            "stencil-test=on",
            "stencil-reference=1",
            "stencil-front=keep,replace,keep,equal",
            "stencil-read-mask=0",
            "stencil-write-mask=0xff",
        ],
        &[
            (16, 16, D3D11_BLUE, "depth quadrant"),
            (48, 16, D3D11_GREEN, "cull quadrant"),
            (16, 48, D3D11_BLENDED, "blend quadrant"),
            (48, 48, D3D11_WRITE_COLOR, "write mask quadrant"),
        ],
    );

    let capture =
        godray_direct3d::d3d11::Capture::load(&capture_path, godray_format::Verification::Complete)
            .expect("state capture loads");
    let frame = capture
        .frame_indices()
        .into_iter()
        .next()
        .expect("state capture holds a frame");
    let draws: Vec<u32> = capture.frames[&frame]
        .commands
        .iter()
        .enumerate()
        .filter(|(_, command)| matches!(command, md11::Command::DrawInstanced { .. }))
        .map(|(index, _)| index as u32 + 1)
        .collect();
    assert_eq!(draws.len(), 6, "state probe draw events: {draws:?}");
    let frame_access = godray_direct3d::dynamic_access_frame_d3d11(&capture, frame, true)
        .expect("state frame dynamic access");
    for event in &draws {
        let single = godray_direct3d::dynamic_access_d3d11(&capture, frame, *event, true)
            .expect("state single event dynamic access");
        assert_eq!(
            frame_access.get(event),
            Some(&single),
            "batched dynamic access diverged for event {event}"
        );
    }
    let same = support::run_ok(
        &registry,
        &[
            "state-diff",
            &capture_arg,
            &draws[0].to_string(),
            &draws[0].to_string(),
        ],
        "state-diff identical events",
    );
    assert!(
        same.starts_with("state-diff identical=1"),
        "identical events differ:\n{same}"
    );
    let different = support::run_ok(
        &registry,
        &[
            "state-diff",
            &capture_arg,
            &draws[0].to_string(),
            &draws[5].to_string(),
        ],
        "state-diff different events",
    );
    assert!(
        different.contains("identical=0") && different.contains("difference category="),
        "different events report no differences:\n{different}"
    );

    let msaa_path = directory.path().join("state-msaa.godray");
    let msaa_env = [("GODRAY_PROBE_SCENARIO", "msaa-mrt")];
    if capture_d3d11_probe(
        &registry,
        "d3d11-state-msaa",
        "d3d11_state",
        &msaa_env,
        1,
        &msaa_path,
    ) {
        let msaa_arg = msaa_path.to_string_lossy().into_owned();
        support::run_ok(&registry, &["validate", &msaa_arg], "MSAA state validation");
        let events = support::run_ok(&registry, &["events", &msaa_arg], "MSAA events");
        assert!(
            events.contains("resolve-subresource") && events.contains("copy-subresource"),
            "MSAA probe events omit resolve/copy:\n{events}"
        );
        let baseline_path = directory.path().join("msaa-baseline.raw");
        d3d11_replay_state(
            &registry,
            &msaa_path,
            &baseline_path,
            &[],
            "MSAA baseline replay",
        );
        let baseline = fs::read(&baseline_path).expect("MSAA baseline raw image written");
        assert_d3d11_pixel(&baseline, 16, 32, D3D11_BLENDED, "MSAA slot 0");
        assert_d3d11_pixel(&baseline, 48, 32, D3D11_BLENDED, "MSAA slot 1");
        let check_msaa = |name: &str, states: &[&str], left: [u8; 4], right: [u8; 4]| {
            let path = directory.path().join(format!("msaa-{name}.raw"));
            d3d11_replay_state(&registry, &msaa_path, &path, states, name);
            let bytes = fs::read(&path).expect("MSAA override raw image written");
            assert_d3d11_pixel(&bytes, 16, 32, left, &format!("{name} slot 0"));
            assert_d3d11_pixel(&bytes, 48, 32, right, &format!("{name} slot 1"));
        };
        check_msaa(
            "alpha-to-coverage",
            &["alpha-to-coverage=on"],
            D3D11_A2C_BLENDED,
            D3D11_A2C_BLENDED,
        );
        check_msaa(
            "sample-mask-one",
            &["sample-mask=0x1"],
            D3D11_ONE_SAMPLE_BLENDED,
            D3D11_ONE_SAMPLE_BLENDED,
        );
        check_msaa(
            "slot-blend-off",
            &["blend[1]=off"],
            D3D11_BLENDED,
            D3D11_UNBLENDED,
        );
        check_msaa(
            "slot-write-mask-red",
            &["write-mask[1]=r"],
            D3D11_BLENDED,
            D3D11_SLOT_RED_MASK,
        );
        check_msaa(
            "slot-write-mask-none",
            &["write-mask[1]=none"],
            D3D11_BLENDED,
            D3D11_BACKGROUND,
        );
    }
}

#[test]
fn direct3d11_msaa_depth_start_content_replays_hardware() {
    let directory = support::TempDir::new("d3d11-msaa-depth-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "d3d11-state-msaa-depth",
        "d3d11_state",
        &[],
        &[("GODRAY_PROBE_SCENARIO", "msaa-depth")],
    ) else {
        return;
    };
    let capture_path = directory.path().join("msaa-depth.godray");
    if !target.capture_skip_or_skip(&capture_path, 1, 1, 30) {
        return;
    }
    drop(target);
    let capture_arg = capture_path.to_string_lossy().into_owned();
    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "MSAA depth capture validation",
    );
    let baseline_path = directory.path().join("msaa-depth-baseline.raw");
    let baseline_arg = baseline_path.to_string_lossy().into_owned();
    let replay = support::run_ok(
        &registry,
        &[
            "replay",
            &capture_arg,
            "--out",
            &baseline_arg,
            "--force",
            "--validate",
        ],
        "MSAA depth replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "MSAA depth replay is not clean:\n{replay}"
    );
    let baseline = fs::read(&baseline_path).expect("MSAA depth raw image written");
    assert_d3d11_pixel(&baseline, 32, 32, [0, 255, 0, 255], "MSAA depth restore");
}

#[test]
fn direct3d12_video_encoder_probe_capture_replay_hardware() {
    let directory = support::TempDir::new("d3d12-video-encode-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "video-encode",
        "d3d12_video_encode",
        &[],
        &[],
    ) else {
        return;
    };
    let capture_path = directory.path().join("encode.godray");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if !target.capture_or_skip(&capture_path, 2, 30) {
        return;
    }
    drop(target);
    let validate = support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "video encode validation",
    );
    assert!(
        validate.contains("valid ") && validate.contains("video 2"),
        "video encode validation omitted its video objects:\n{validate}"
    );
    let events = support::run_ok(&registry, &["events", &capture_arg], "video encode events");
    assert!(
        events.contains("video-encode") && events.contains("video-resolve-metadata"),
        "video encode events:\n{events}"
    );
    let capture =
        godray_direct3d::d3d12::Capture::load(&capture_path, godray_format::Verification::Complete)
            .expect("video encode capture loads");
    let frames: Vec<u32> = capture.frame_indices();
    assert!(
        frames.len() >= 2,
        "video encode capture must hold two frames"
    );
    assert!(
        capture
            .video_objects
            .values()
            .any(|object| matches!(object, md::VideoObject::Encoder { .. }))
            && capture
                .video_objects
                .values()
                .any(|object| matches!(object, md::VideoObject::EncoderHeap { .. })),
        "video encode capture omits its encoder objects"
    );
    let bitstream = capture
        .resources
        .iter()
        .find(|(_, entry)| entry.name == "encode-bitstream")
        .map(|(id, _)| *id)
        .expect("capture holds the bitstream buffer");
    let resolved = capture
        .resources
        .iter()
        .find(|(_, entry)| entry.name == "encode-resolved")
        .map(|(id, _)| *id)
        .expect("capture holds the resolved metadata buffer");
    for &frame in &frames {
        assert!(
            capture.frames[&frame]
                .commands()
                .any(|command| matches!(command, md::Command::VideoEncodeFrame { .. })),
            "frame {frame} omits VideoEncodeFrame"
        );
        assert!(
            capture.frames[&frame].commands().any(|command| matches!(
                command,
                md::Command::VideoResolveEncoderOutputMetadata { .. }
            )),
            "frame {frame} omits VideoResolveEncoderOutputMetadata"
        );
        let bitstream_bytes = capture
            .content(frame, bitstream, ContentStage::End)
            .expect("bitstream end content");
        assert!(
            bitstream_bytes.len() >= 5
                && bitstream_bytes[..4] == [0, 0, 0, 1]
                && bitstream_bytes[4] & 0x1f == 5,
            "frame {frame} bitstream does not start with an IDR NAL unit: {:?}",
            &bitstream_bytes[..bitstream_bytes.len().min(8)]
        );
        let metadata = capture
            .content(frame, resolved, ContentStage::End)
            .expect("resolved metadata end content");
        assert!(
            metadata.len() >= 0x40,
            "frame {frame} resolved metadata is short"
        );
        let encode_errors = u64::from_le_bytes(metadata[..8].try_into().unwrap());
        let written = u64::from_le_bytes(metadata[0x38..0x40].try_into().unwrap());
        assert_eq!(encode_errors, 0, "frame {frame} reported encode errors");
        assert!(
            written > 0 && written <= 1024 * 1024,
            "frame {frame} reports {written} written bitstream bytes"
        );

        let frame_arg = frame.to_string();
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
            "video encode replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validation errors 0"),
            "video encode frame {frame} replay is not clean:\n{replay}"
        );
    }
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "video encode audit");
    assert!(
        !audit.contains("category=sync") && !audit.contains("severity=error"),
        "video encode audit raised false findings:\n{audit}"
    );
}

fn d3d11_tile_pattern(tag: u8) -> Vec<u8> {
    let mut data = vec![0u8; 65536];
    for (index, byte) in data.iter_mut().enumerate() {
        *byte = tag
            .wrapping_mul(31)
            .wrapping_add((index % 251) as u8)
            .wrapping_add((index / 997) as u8);
    }
    data
}

fn d3d11_buffer_flags(desc: &md11::ResourceDesc) -> Option<u32> {
    match &desc.kind {
        md11::ResourceKind::Buffer(buffer) => Some(buffer.misc_flags),
        _ => None,
    }
}

fn d3d11_texture_flags(desc: &md11::ResourceDesc) -> Option<u32> {
    match &desc.kind {
        md11::ResourceKind::Texture2D(texture) => Some(texture.misc_flags),
        _ => None,
    }
}

#[test]
fn direct3d12_constant_buffer_array_probe_captures_replays_hardware() {
    let directory = support::TempDir::new("d3d12-cbuffer-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let mut tested = 0usize;
    for mode in ["fixed", "unbounded", "readonly"] {
        let name = format!("cbuffer-{mode}");
        let Some(target) = support::launch_or_skip(
            &registry,
            "direct3d",
            &name,
            "d3d12_cbuffer",
            &[],
            &[("GODRAY_PROBE_MODE", mode)],
        ) else {
            continue;
        };
        let capture_path = directory.path().join(format!("{mode}.godray"));
        let capture_arg = capture_path.to_string_lossy().into_owned();
        if !target.capture_or_skip(&capture_path, 1, 30) {
            continue;
        }
        drop(target);
        support::run_ok(&registry, &["validate", &capture_arg], mode);
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--validate"],
            &format!("{mode} cbuffer replay"),
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validation errors 0"),
            "{mode} cbuffer replay is not clean:\n{replay}"
        );
        let reflection = support::run_ok(
            &registry,
            &["reflection", &capture_arg],
            &format!("{mode} cbuffer reflection"),
        );
        match mode {
            "fixed" => assert!(
                reflection.contains("name=params") && reflection.contains("array=2"),
                "fixed cbuffer reflection omits the fixed-size array:\n{reflection}"
            ),
            "unbounded" => assert!(
                reflection.contains("name=params") && reflection.contains("array=4294967295"),
                "unbounded cbuffer reflection omits the runtime array:\n{reflection}"
            ),
            "readonly" => assert!(
                reflection.contains("kind=\"storage buffer\"")
                    && reflection.contains("name=input")
                    && reflection.contains("name=output"),
                "readonly probe reflection omits the storage buffers:\n{reflection}"
            ),
            _ => {}
        }
        if matches!(mode, "fixed" | "unbounded") {
            let events = support::run_ok(
                &registry,
                &["events", &capture_arg],
                &format!("{mode} cbuffer events"),
            );
            let event = event_id(&events, "dispatch")
                .unwrap_or_else(|| panic!("{mode} cbuffer capture omits the dispatch:\n{events}"));
            let constants = support::run_ok(
                &registry,
                &["constants", &capture_arg, event, "--stage", "compute"],
                &format!("{mode} cbuffer constants"),
            );
            assert!(
                constants.contains("name=params[0]")
                    && constants.contains("name=params[1]")
                    && constants.contains("value={v=(1.5,0,0,0),n=10}")
                    && constants.contains("value={v=(2.5,0,0,0),n=20}"),
                "{mode} cbuffer constants omit the array elements:\n{constants}"
            );
        }
        tested += 1;
    }
    if let Some(target) = support::launch_or_skip(
        &registry,
        "direct3d",
        "cbuffer-linalg",
        "d3d12_cbuffer",
        &[],
        &[("GODRAY_PROBE_MODE", "linalg")],
    ) {
        let capture_path = directory.path().join("linalg.godray");
        let capture_arg = capture_path.to_string_lossy().into_owned();
        if target.capture_or_skip(&capture_path, 1, 30) {
            drop(target);
            support::run_ok(&registry, &["validate", &capture_arg], "linalg validation");
            let replay = support::run_ok(
                &registry,
                &["replay", &capture_arg, "--validate"],
                "linalg replay",
            );
            assert!(
                replay.contains("compare identical") && replay.contains("validation errors 0"),
                "linalg replay is not clean:\n{replay}"
            );
            let reflection = support::run_ok(
                &registry,
                &["reflection", &capture_arg],
                "linalg reflection",
            );
            assert!(
                reflection.contains("shaderModel") && reflection.contains("version=6.10"),
                "linalg reflection omits shader model 6.10:\n{reflection}"
            );
            tested += 1;
        }
    }
    if tested == 0 {
        eprintln!("skipping Direct3D 12 constant buffer hardware test: no mode supported");
    }
}

#[test]
fn direct3d12_dynamic_access_frame_batch_matches_single_hardware() {
    let directory = support::TempDir::new("d3d12-dynamic-access-batch");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let mut tested = 0usize;
    for probe in ["d3d12_state", "d3d12_work_graph", "d3d12_ray_tracing"] {
        let name = format!("access-batch-{probe}");
        let Some(target) = support::launch_or_skip(&registry, "direct3d", &name, probe, &[], &[])
        else {
            continue;
        };
        let capture_path = directory.path().join(format!("{probe}.godray"));
        if !target.capture_or_skip(&capture_path, 1, 30) {
            continue;
        }
        drop(target);
        let capture = godray_direct3d::d3d12::Capture::load(
            &capture_path,
            godray_format::Verification::Complete,
        )
        .expect("dynamic access capture loads");
        let frame = *capture
            .frame_indices()
            .first()
            .expect("dynamic access capture holds a frame");
        let batched = godray_direct3d::dynamic_access_frame(&capture, frame, false, 1 << 12)
            .expect("frame dynamic access batch");
        let commands: Vec<u32> = capture.frames[&frame]
            .commands()
            .enumerate()
            .filter(|(_, command)| {
                matches!(
                    command,
                    md::Command::DrawInstanced { .. }
                        | md::Command::DrawIndexedInstanced { .. }
                        | md::Command::Dispatch { .. }
                        | md::Command::DispatchMesh { .. }
                        | md::Command::DispatchRays { .. }
                        | md::Command::DispatchGraph { .. }
                        | md::Command::ExecuteIndirect { .. }
                )
            })
            .map(|(index, _)| index as u32 + 1)
            .collect();
        let mut traced = 0usize;
        for &event in &commands {
            let single = godray_direct3d::dynamic_access(&capture, frame, event, false, 1 << 12);
            let Ok(single) = single else {
                continue;
            };
            assert_eq!(
                batched.get(&event),
                Some(&single),
                "{probe}: dynamic access batch diverged for event {event}"
            );
            traced += 1;
        }
        assert!(
            traced > 0,
            "{probe}: dynamic access probe traced no action events"
        );
        if let Some(&selected) = commands.iter().find(|event| batched.contains_key(event)) {
            let selected_events = [selected];
            let subset = godray_direct3d::dynamic_access_frame_events(
                &capture,
                frame,
                &selected_events,
                false,
                1 << 12,
            )
            .expect("selected dynamic access batch");
            assert_eq!(
                subset.get(&selected),
                batched.get(&selected),
                "{probe}: selected dynamic access batch diverged for event {selected}"
            );
        }
        tested += 1;
    }
    if tested == 0 {
        eprintln!("skipping Direct3D 12 dynamic access batch test: no capture supported");
    }
}

#[test]
fn direct3d11_sparse_and_reuse_probe_capture_replay_hardware() {
    let directory = support::TempDir::new("d3d11-content-hardware");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();

    let sparse_path = directory.path().join("sparse.godray");
    if capture_d3d11_ready_probe(&registry, "d3d11-sparse", "d3d11_sparse", 2, &sparse_path) {
        let capture_arg = sparse_path.to_string_lossy().into_owned();
        let validate = support::run_ok(&registry, &["validate", &capture_arg], "sparse validation");
        assert!(
            validate.contains("valid ") && validate.contains("tileOperations "),
            "sparse validation omits tile operations:\n{validate}"
        );
        let sync = support::run_ok(&registry, &["sync", &capture_arg], "sparse sync");
        assert!(
            sync.contains("tiled-resource-barrier"),
            "sparse sync omits the tiled resource barrier:\n{sync}"
        );
        let capture = godray_direct3d::d3d11::Capture::load(
            &sparse_path,
            godray_format::Verification::Complete,
        )
        .expect("sparse capture loads");
        let frame = capture.select_frame(None).unwrap();
        assert!(
            capture
                .tile_operations
                .iter()
                .any(|(_, operation)| matches!(
                    operation,
                    md11::TileOperation::Resize { new_size, .. } if *new_size == 8 * 65536
                )),
            "capture did not record the tile pool resize"
        );
        assert!(
            capture
                .tile_operations
                .iter()
                .any(|(_, operation)| matches!(operation, md11::TileOperation::Update(_))),
            "capture did not record tile mapping updates"
        );
        assert!(
            capture
                .tile_operations
                .iter()
                .any(|(_, operation)| matches!(operation, md11::TileOperation::Copy(_))),
            "capture did not record tile mapping copies"
        );
        let tiled_buffer = capture
            .resources
            .values()
            .find(|entry| {
                d3d11_buffer_flags(&entry.resource).is_some_and(|flags| flags & 0x4_0000 != 0)
            })
            .map(|entry| entry.id)
            .expect("captured tiled buffer");
        let readback = capture
            .resources
            .values()
            .find(|entry| {
                matches!(
                    &entry.resource.kind,
                    md11::ResourceKind::Buffer(buffer)
                        if buffer.misc_flags == 0 && buffer.byte_width == 65536
                )
            })
            .map(|entry| entry.id)
            .expect("captured readback buffer");
        let tiled_texture = capture
            .resources
            .values()
            .find(|entry| {
                d3d11_texture_flags(&entry.resource).is_some_and(|flags| flags & 0x4_0000 != 0)
            })
            .map(|entry| entry.id)
            .expect("captured tiled texture");
        let tile_pools: Vec<_> = capture
            .resources
            .values()
            .filter(|entry| {
                d3d11_buffer_flags(&entry.resource).is_some_and(|flags| flags & 0x2_0000 != 0)
            })
            .map(|entry| entry.id)
            .collect();
        assert_eq!(tile_pools.len(), 2, "probe creates two tile pools");
        let pool_content: Vec<_> = tile_pools
            .iter()
            .filter_map(|pool| {
                capture
                    .content(frame, *pool, ContentStage::End)
                    .map(|data| (*pool, data))
            })
            .collect();
        assert_eq!(pool_content.len(), 1, "buffer tile pool is snapshotted");
        assert_eq!(pool_content[0].1.len(), 8 * 65536);
        let expected = d3d11_tile_pattern(2);
        let readback_content = capture
            .content(frame, readback, ContentStage::End)
            .expect("readback end content");
        assert_eq!(readback_content, expected.as_slice());
        let buffer_start = capture
            .content(frame, tiled_buffer, ContentStage::Start)
            .expect("tiled buffer start content");
        let buffer_end = capture
            .content(frame, tiled_buffer, ContentStage::End)
            .expect("tiled buffer end content");
        assert_eq!(buffer_start.len(), 4 * 65536);
        assert_eq!(buffer_end.len(), 4 * 65536);
        assert_eq!(
            &buffer_start[..65536],
            d3d11_tile_pattern(1).as_slice(),
            "copied tile mapping content is captured at frame start"
        );
        assert_eq!(
            &buffer_start[65536..2 * 65536],
            d3d11_tile_pattern(1).as_slice(),
            "tiled buffer second tile is captured"
        );
        assert_eq!(
            &buffer_end[3 * 65536..4 * 65536],
            d3d11_tile_pattern(0xc3).as_slice(),
            "frame tile update is captured at frame end"
        );
        let texture_size =
            godray_direct3d::d3d11::canonical_size(&capture.resources[&tiled_texture].resource)
                .unwrap() as usize;
        let texture_start = capture
            .content(frame, tiled_texture, ContentStage::Start)
            .expect("tiled texture start content");
        let texture_end = capture
            .content(frame, tiled_texture, ContentStage::End)
            .expect("tiled texture end content");
        assert_eq!(texture_start.len(), texture_size);
        assert_eq!(texture_end.len(), texture_size);

        let replay = d3d11_replay_clean(&registry, &sparse_path, "sparse replay");
        assert!(replay.contains("compare identical"));
        let exported = directory.path().join("readback.raw");
        let exported_arg = exported.to_string_lossy().into_owned();
        let readback_arg = readback.raw().to_string();
        support::run_ok(
            &registry,
            &[
                "content",
                &capture_arg,
                "--resource",
                &readback_arg,
                "--stage",
                "end",
                "--out",
                &exported_arg,
                "--force",
            ],
            "readback content export",
        );
        let bytes = fs::read(&exported).expect("exported readback");
        assert_eq!(bytes, expected);
    }

    let reuse_path = directory.path().join("reuse.godray");
    if capture_d3d11_probe(&registry, "d3d11-reuse", "d3d11_reuse", &[], 2, &reuse_path) {
        let capture_arg = reuse_path.to_string_lossy().into_owned();
        support::run_ok(&registry, &["validate", &capture_arg], "reuse validation");
        let capture = godray_direct3d::d3d11::Capture::load(
            &reuse_path,
            godray_format::Verification::Complete,
        )
        .expect("reuse capture loads");
        let frames: Vec<u32> = capture.frame_indices().into_iter().take(2).collect();
        assert_eq!(frames.len(), 2, "reuse capture must hold two frames");
        let (resource_id, resource) = capture
            .resources
            .iter()
            .find(|(_, entry)| {
                matches!(
                    &entry.resource.kind,
                    md11::ResourceKind::Texture2D(texture)
                        if texture.width == 16
                            && texture.height == 16
                            && texture.mip_levels == 3
                            && texture.format == 28
                )
            })
            .expect("reuse capture holds the 16x16 mipmapped partial texture");
        let resource_id = *resource_id;
        let ranges = godray_direct3d::d3d11::content_ranges(&resource.resource)
            .expect("mipmapped texture has subresource ranges");
        assert_eq!(
            ranges.iter().map(|range| range.len).collect::<Vec<_>>(),
            vec![1024, 256, 64]
        );
        let mut previous_end: Option<Vec<u8>> = None;
        for &frame in &frames {
            let entry = capture.frames.get(&frame).expect("captured frame exists");
            let writes: Vec<&md11::Command> = entry
                .commands
                .iter()
                .filter(|command| {
                    matches!(
                        command,
                        md11::Command::UpdateSubresource {
                            destination,
                            destination_subresource: 0,
                            ..
                        } if *destination == resource_id
                    )
                })
                .collect();
            assert_eq!(writes.len(), 1, "frame {frame} subresource update count");
            let md11::Command::UpdateSubresource { data, .. } = writes[0] else {
                unreachable!();
            };
            let start = capture
                .content(frame, resource_id, ContentStage::Start)
                .unwrap();
            let end = capture
                .content(frame, resource_id, ContentStage::End)
                .unwrap();
            assert_eq!(start.len(), 1344);
            assert_eq!(end.len(), 1344);
            assert_eq!(&end[..1024], data.as_slice());
            assert_eq!(&end[1024..], &start[1024..]);
            if let Some(previous) = &previous_end {
                assert_eq!(start, previous.as_slice());
            }
            previous_end = Some(end.to_vec());
            if frame == frames[1] {
                assert!(
                    capture.content_part_reuses.contains_key(&(
                        frame,
                        resource_id,
                        ContentStage::End
                    )),
                    "frame {frame} partial texture end must reuse unchanged subresources"
                );
            }
        }
        d3d11_replay_clean(&registry, &reuse_path, "reuse replay");
        let summary = support::run_ok(&registry, &["summary", &capture_arg], "reuse summary");
        assert!(
            summary.contains("contentCapture ") && summary.contains("contentDedup "),
            "reuse summary lacks content statistics:\n{summary}"
        );
    }
}
