#![cfg(target_os = "windows")]

mod support;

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
        let target = match support::launch_env(&registry, api, name, probe, &[], &[]) {
            Ok(target) => target,
            Err(support::LaunchFailure::Unsupported(reason)) => {
                eprintln!("skipping {name} re-arm hardware case: {reason}");
                continue;
            }
            Err(support::LaunchFailure::Failed(reason)) => {
                panic!("{name} probe launch failed: {reason}");
            }
        };
        let first = directory.path().join(format!("{name}-first.lcap"));
        let second = directory.path().join(format!("{name}-second.lcap"));
        if let Err(failure) = target.try_capture(&first, 1, 30) {
            match failure {
                support::LaunchFailure::Unsupported(reason) => {
                    eprintln!("skipping {name} re-arm hardware case: {reason}");
                    continue;
                }
                support::LaunchFailure::Failed(message) => {
                    panic!("{name} first capture failed: {message}");
                }
            }
        }
        let armed = support::run_ok(
            &registry,
            &["arm", "--target", name],
            &format!("{name} re-arm"),
        );
        assert_eq!(armed, format!("arm {name}\n"));
        if let Err(failure) = target.try_capture(&second, 1, 30) {
            match failure {
                support::LaunchFailure::Unsupported(reason) => {
                    eprintln!("skipping {name} re-arm hardware case: {reason}");
                    continue;
                }
                support::LaunchFailure::Failed(message) => {
                    panic!("{name} second capture failed: {message}");
                }
            }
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
