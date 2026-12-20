#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_frame::capture::FrameOp;
use lampas_frame::{Capture, Frame};
use lampas_model::vulkan::{BuildGeometry, Command as VulkanCommand};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-ray-tracing-lss-hardware-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn lampas(registry: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(arguments)
        .env("LAMPAS_TARGET_DIR", registry)
        .output()
        .unwrap()
}

struct Target {
    registry: PathBuf,
    name: String,
}

impl Drop for Target {
    fn drop(&mut self) {
        let _ = lampas(
            &self.registry,
            &["stop", "--target", &self.name, "--timeout", "5"],
        );
    }
}

fn output_log(registry: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(registry.join(name).join("output.log")).ok()
}

fn launch(registry: &Path, name: &str, probe: &Path) -> Result<Target, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "vulkan", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .output()
        .unwrap();
    if !output.status.success() {
        return Err(format!(
            "launch failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        ));
    }
    let target = Target {
        registry: registry.to_path_buf(),
        name: name.to_owned(),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let output = lampas(registry, &["targets"]);
        if text(&output.stdout).contains(name) {
            return Ok(target);
        }
        if let Some(log) = output_log(registry, name)
            && let Some(line) = log.lines().find(|line| line.contains("probe error:"))
        {
            return Err(line.to_owned());
        }
        if Instant::now() >= deadline {
            let log = output_log(registry, name).unwrap_or_default();
            panic!("target {name} never appeared in the registry:\n{log}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn wait_ready(registry: &Path, name: &str) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(log) = output_log(registry, name) {
            if log.contains("probe ready") {
                return Ok(());
            }
            if let Some(line) = log.lines().find(|line| line.contains("probe error:")) {
                return Err(line.to_owned());
            }
        }
        if Instant::now() >= deadline {
            let log = output_log(registry, name).unwrap_or_default();
            return Err(format!("probe {name} never became ready:\n{log}"));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("linear swept spheres unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("not running")
        || reason.contains("reading ")
}

fn run_ok(registry: &Path, arguments: &[&str], label: &str) -> String {
    let output = lampas(registry, arguments);
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(
        output.status.success(),
        "{label} failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    stdout
}

#[test]
fn linear_swept_spheres_capture_replay_query_and_json_hardware() {
    let directory = TempDir::new("lss");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_ray_tracing_lss_probe"));
    let target = match launch(&registry, "ray-tracing-lss", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan ray tracing linear swept spheres hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("linear swept spheres probe launch failed: {reason}"),
    };
    if let Err(reason) = wait_ready(&registry, &target.name) {
        if skip(&reason) {
            eprintln!("skipping Vulkan ray tracing linear swept spheres hardware test: {reason}");
            return;
        }
        panic!("linear swept spheres probe failed before capture: {reason}");
    }
    let capture_path = directory.path().join("linearsweptspheres.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &[
            "capture",
            "--target",
            &target.name,
            "--frames",
            "1",
            "--timeout",
            "30",
            "--out",
            &capture_arg,
        ],
    );
    if !output.status.success() {
        let reason = format!(
            "capture failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        );
        if skip(&reason) {
            eprintln!("skipping Vulkan ray tracing linear swept spheres hardware test: {reason}");
            return;
        }
        panic!("linear swept spheres capture failed: {reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");

    let capture = Capture::load_verified(&capture_path).unwrap();
    let frame_index = *capture.frames.first().expect("capture holds a frame");
    let frame = Frame::build(&capture, frame_index).unwrap();
    let mut seen_spheres = false;
    let mut seen_lss = false;
    for operation in capture.frame_ops_for(frame_index) {
        let FrameOp::Submit(submission) = operation else {
            continue;
        };
        for recording in &submission.command_buffers {
            let mut stream = capture.command_stream(recording.recording).unwrap();
            while let Some(command) = stream.next_command() {
                let VulkanCommand::BuildAccelerationStructures { builds } = &*command.unwrap()
                else {
                    continue;
                };
                for build in builds {
                    for geometry in &build.geometries {
                        match geometry {
                            BuildGeometry::Spheres { .. } => seen_spheres = true,
                            BuildGeometry::LinearSweptSpheres { .. } => seen_lss = true,
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    assert!(seen_spheres, "capture records the spheres geometry build");
    assert!(
        seen_lss,
        "capture records the linear swept spheres geometry build"
    );
    assert_eq!(frame.frame, frame_index);
    assert!(
        capture
            .objects
            .iter()
            .any(|entry| matches!(&entry.object, lampas_model::vulkan::Object::AccelerationStructure(structure) if structure.kind == 1))
    );

    let frame_arg = frame_index.to_string();
    let replay = run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "linear swept spheres replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "linear swept spheres replay is not clean:\n{replay}"
    );
    assert!(
        !replay.contains("compare unproven") && !replay.contains("logical device has been lost"),
        "linear swept spheres replay is not provable:\n{replay}"
    );

    let report = run_ok(
        &registry,
        &["acceleration", &capture_arg, "--frame", &frame_arg],
        "linear swept spheres report",
    );
    assert!(
        report.contains("structures 2\n"),
        "report misses acceleration structures:\n{report}"
    );
    assert!(
        report.contains("geometry 0 spheres flags 0 primitives 2")
            && report.contains("radius-format R32_SFLOAT radius-stride 4")
            && report.contains("index-format U16_UINT index-stride 2"),
        "report misses spheres geometry:\n{report}"
    );
    assert!(
        report.contains("geometry 0 linear-swept-spheres flags 0 primitives 2")
            && report.contains("indexing-mode LIST end-caps CHAINED"),
        "report misses list indexing geometry:\n{report}"
    );
    assert!(
        report.contains("geometry 1 linear-swept-spheres flags 0 primitives 2")
            && report.contains("indexing-mode SUCCESSIVE end-caps CHAINED"),
        "report misses successive indexing geometry:\n{report}"
    );

    let json = run_ok(
        &registry,
        &[
            "acceleration",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--json",
        ],
        "linear swept spheres json",
    );
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    let structures = parsed["structures"].as_array().expect("structures array");
    assert_eq!(structures.len(), 2);
    let geometries: Vec<&serde_json::Value> = structures
        .iter()
        .flat_map(|structure| structure["geometry"].as_array().unwrap())
        .collect();
    assert!(geometries.iter().any(|geometry| {
        geometry["kind"] == "spheres"
            && geometry["primitives"] == 2
            && geometry["radius_format"] == "R32_SFLOAT"
            && geometry["index_stride"] == 2
    }));
    assert!(geometries.iter().any(|geometry| {
        geometry["kind"] == "linear-swept-spheres"
            && geometry["primitives"] == 2
            && geometry["indexing_mode"] == "LIST"
            && geometry["end_caps_mode"] == "CHAINED"
    }));
    assert!(geometries.iter().any(|geometry| {
        geometry["kind"] == "linear-swept-spheres" && geometry["indexing_mode"] == "SUCCESSIVE"
    }));
}
