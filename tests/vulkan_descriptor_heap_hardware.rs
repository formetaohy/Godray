#![cfg(target_os = "windows")]

mod support;

#[test]
fn descriptor_heap_host_writes_survive_multi_frame_replay_hardware() {
    let directory = support::TempDir::new("vulkan-descriptor-heap-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(
        &registry,
        "vulkan",
        "descriptor-heap-probe",
        "vk_descriptor_heap",
        &[],
        &[],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Vulkan descriptor heap hardware test: {reason}");
            return;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("descriptor heap probe launch failed: {reason}")
        }
    };
    let capture_path = directory.path().join("descriptor-heap.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if let Err(failure) = target.try_capture(&capture_path, 2, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping Vulkan descriptor heap hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("descriptor heap capture failed: {message}");
            }
        }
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
