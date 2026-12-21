#![cfg(target_os = "windows")]

mod support;

use lampas_model::direct3d as md;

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
    let target = match support::launch_env(
        &registry,
        "direct3d",
        "video-decode",
        "d3d12_video_decode",
        &[],
        &[],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Direct3D 12 video decode hardware test: {reason}");
            return;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("video decode probe launch failed: {reason}")
        }
    };
    let capture_path = directory.path().join("video.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if let Err(failure) = target.try_capture(&capture_path, 4, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping Direct3D 12 video decode hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("video decode capture failed: {message}");
            }
        }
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
