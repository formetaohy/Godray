#![cfg(target_os = "windows")]

mod support;

use lampas_model::direct3d as md;

#[test]
fn direct3d12_pipeline_library_unbind_and_enhanced_barrier_range_hardware() {
    let directory = support::TempDir::new("d3d12-compat-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(
        &registry,
        "direct3d",
        "compat-probe",
        "d3d12_compat",
        &[],
        &[],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Direct3D 12 compat hardware test: {reason}");
            return;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("compat probe launch failed: {reason}")
        }
    };
    let capture_path = directory.path().join("compat.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if let Err(failure) = target.try_capture(&capture_path, 2, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping Direct3D 12 compat hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("compat capture failed: {message}");
            }
        }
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
