#![cfg(target_os = "windows")]

mod support;

#[test]
fn vulkan_pipeline_audit_reports_missing_sampler_array_element_and_vertex_buffer_hardware() {
    let directory = support::TempDir::new("vulkan-audit-hardware");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = support::launch_env(&registry, "vulkan", "audit-probe", "vk_audit", &[], &[])
        .unwrap_or_else(|failure| match failure {
            support::LaunchFailure::Unsupported(reason) => {
                panic!("vk_audit probe unexpectedly unsupported: {reason}")
            }
            support::LaunchFailure::Failed(reason) => {
                panic!("vk_audit probe launch failed: {reason}")
            }
        });
    let capture_path = directory.path().join("audit.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    target
        .try_capture(&capture_path, 1, 30)
        .unwrap_or_else(|failure| match failure {
            support::LaunchFailure::Unsupported(reason) => {
                panic!("vk_audit capture unexpectedly unsupported: {reason}")
            }
            support::LaunchFailure::Failed(message) => {
                panic!("vk_audit capture failed: {message}")
            }
        });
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
