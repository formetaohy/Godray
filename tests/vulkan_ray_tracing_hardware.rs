#![cfg(target_os = "windows")]

mod support;

use std::fs;

#[test]
fn vulkan_ray_tracing_probe_reports_sbt_and_overlap_hardware() {
    let directory = support::TempDir::new("vulkan-ray-tracing-diagnostics");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(
        &registry,
        "vulkan",
        "ray-tracing-probe",
        "vk_ray_tracing",
        &[],
        &[],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Vulkan ray tracing diagnostics hardware test: {reason}");
            return;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("ray tracing probe launch failed: {reason}");
        }
    };
    let capture_path = directory.path().join("ray-tracing.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if let Err(failure) = target.try_capture(&capture_path, 1, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping Vulkan ray tracing diagnostics hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("ray tracing capture failed: {message}");
            }
        }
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
}
