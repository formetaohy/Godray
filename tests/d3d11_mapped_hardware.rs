#![cfg(target_os = "windows")]

mod support;

use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;

#[test]
fn persistent_mapped_buffer_changes_between_frames_replay_identically_hardware() {
    let directory = support::TempDir::new("d3d11-mapped-hardware-persistent");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(
        &registry,
        "direct3d",
        "mapped-probe",
        "d3d11_mapped",
        &[],
        &[],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Direct3D 11 mapped buffer hardware test: {reason}");
            return;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("mapped buffer probe launch failed: {reason}")
        }
    };
    let capture_path = directory.path().join("mapped.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if let Err(failure) = target.try_capture(&capture_path, 2, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping Direct3D 11 mapped buffer hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("mapped buffer capture failed: {message}");
            }
        }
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
                md::ResourceKind::Buffer(buffer)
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
