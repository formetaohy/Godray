#![cfg(target_os = "windows")]

mod support;

fn assert_probe_overdraw(api: &str, probe: &str, expect_reflection_io: bool) {
    let directory = support::TempDir::new(&format!("overdraw-{probe}"));
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(&registry, api, probe, probe, &[], &[]) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping {probe} overdraw hardware test: {reason}");
            return;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("{probe} probe launch failed: {reason}")
        }
    };
    let capture_path = directory.path().join(format!("{probe}.lcap"));
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if let Err(failure) = target.try_capture(&capture_path, 1, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping {probe} overdraw hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("{probe} capture failed: {message}");
            }
        }
    }
    drop(target);
    let overdraw = support::run_ok(&registry, &["overdraw", &capture_arg], "overdraw");
    assert!(
        overdraw.contains("events=6 passes=1 diagnostics=0"),
        "{probe} overdraw summary:\n{overdraw}"
    );
    assert!(
        overdraw.contains("width=64 height=64 fragments=5120 covered=4096 max=2 average=1.25"),
        "{probe} overdraw totals:\n{overdraw}"
    );
    assert!(
        overdraw.lines().any(|line| {
            line.starts_with("overdrawEvent event=")
                && line.contains("fragments=0 covered=0 max=0 average=0")
        }),
        "{probe} overdraw includes the culled draw:\n{overdraw}"
    );
    if expect_reflection_io {
        let reflection = support::run_ok(&registry, &["reflection", &capture_arg], "reflection");
        assert!(
            reflection.lines().any(|line| line.starts_with("io ")),
            "{probe} reflection lacks stage io:\n{reflection}"
        );
    }
    let audit = support::run_ok(&registry, &["audit", &capture_arg], "audit");
    assert!(
        !audit.contains("category=shader-interface"),
        "{probe} matching interfaces raised audit findings:\n{audit}"
    );
    assert!(
        !audit.contains("category=pipeline"),
        "{probe} valid pipeline state raised audit findings:\n{audit}"
    );
    let stats = support::run_ok(&registry, &["stats", &capture_arg], "stats");
    assert!(
        stats.contains("anomalies nan=0 posInf=0 negInf=0 negative=0 aboveOne=0"),
        "{probe} stats anomalies:\n{stats}"
    );
    assert!(
        stats
            .lines()
            .any(|line| line.starts_with("histogram r bins=16 ")),
        "{probe} stats lacks a channel histogram:\n{stats}"
    );
    let overlay_path = directory.path().join(format!("{probe}-overlay.png"));
    let overlay_arg = overlay_path.to_string_lossy().into_owned();
    let stats_overlay = support::run_ok(
        &registry,
        &["stats", &capture_arg, "--out", &overlay_arg],
        "stats overlay",
    );
    assert_eq!(
        stats_overlay, stats,
        "{probe} stats output changed with --out"
    );
    let png = std::fs::read(&overlay_path).unwrap();
    assert!(
        png.starts_with(b"\x89PNG\r\n\x1a\n") && png.len() > 8,
        "{probe} stats --out did not write a PNG"
    );
    let events = support::run_ok(&registry, &["events", &capture_arg, "--draws"], "events");
    let event = events
        .lines()
        .find_map(|line| {
            if !line.contains("draw") {
                return None;
            }
            line.split_whitespace()
                .find_map(|token| token.parse::<u32>().ok())
        })
        .unwrap_or_else(|| panic!("{probe} lists no draw event:\n{events}"));
    let geometry = support::run_ok(
        &registry,
        &["geometry", &capture_arg, &event.to_string()],
        "geometry",
    );
    assert!(
        geometry.contains("mesh topology=triangle-list"),
        "{probe} geometry lacks mesh analysis:\n{geometry}"
    );
}

#[test]
fn overdraw_reports_fragment_coverage_across_hardware_apis() {
    assert_probe_overdraw("vulkan", "vk_state", true);
    assert_probe_overdraw("direct3d", "d3d11_state", true);
    assert_probe_overdraw("direct3d", "d3d12_state", false);
}
