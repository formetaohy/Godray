#![cfg(target_os = "windows")]

mod support;

use lampas_model::ContentStage;

#[test]
fn persistent_mapped_buffer_changes_between_frames_replay_identically_hardware() {
    let directory = support::TempDir::new("d3d-mapped-hardware-persistent");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(
        &registry,
        "direct3d",
        "mapped-probe",
        "d3d12_mapped",
        &[],
        &[],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Direct3D 12 mapped buffer hardware test: {reason}");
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
                eprintln!("skipping Direct3D 12 mapped buffer hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("mapped buffer capture failed: {message}");
            }
        }
    }
    drop(target);
    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .expect("mapped capture loads");
    let frames: Vec<u32> = capture.frame_indices().into_iter().collect();
    assert!(frames.len() >= 2, "mapped capture holds two frames");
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
