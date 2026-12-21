#![cfg(target_os = "windows")]

mod support;

use std::fs;

#[test]
fn direct3d12_ray_tracing_probe_reports_sbt_and_overlap_hardware() {
    let directory = support::TempDir::new("direct3d-ray-tracing-diagnostics");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(
        &registry,
        "direct3d",
        "ray-tracing-probe",
        "d3d12_ray_tracing",
        &[],
        &[],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Direct3D 12 ray tracing diagnostics hardware test: {reason}");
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
                eprintln!("skipping Direct3D 12 ray tracing diagnostics hardware test: {reason}");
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
}
