#![cfg(target_os = "windows")]

mod support;

fn assert_indirect_audit(api: &str, probe: &str) {
    let directory = support::TempDir::new(&format!("indirect-audit-{probe}"));
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(
        &registry,
        api,
        probe,
        probe,
        &[],
        &[("LAMPAS_PROBE_MODE", "indirect_missing")],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping {probe} indirect audit hardware test: {reason}");
            return;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("{probe} probe launch failed: {reason}")
        }
    };
    let capture_path = directory.path().join("indirect-missing.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if let Err(failure) = target.try_capture(&capture_path, 1, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping {probe} indirect audit hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("{probe} indirect capture failed: {message}");
            }
        }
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
