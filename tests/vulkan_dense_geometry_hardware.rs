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
            "lampas-vulkan-dense-geometry-hardware-{name}-{}",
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
    reason.contains("dense geometry format unsupported")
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
fn dense_geometry_capture_replay_query_and_json_hardware() {
    let directory = TempDir::new("dgf");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_dense_geometry_probe"));
    let target = match launch(&registry, "dense-geometry", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan dense geometry format hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("dense geometry probe launch failed: {reason}"),
    };
    if let Err(reason) = wait_ready(&registry, &target.name) {
        if skip(&reason) {
            eprintln!("skipping Vulkan dense geometry format hardware test: {reason}");
            return;
        }
        panic!("dense geometry probe failed before capture: {reason}");
    }
    let capture_path = directory.path().join("densegeometry.lcap");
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
            eprintln!("skipping Vulkan dense geometry format hardware test: {reason}");
            return;
        }
        panic!("dense geometry capture failed: {reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");

    let capture = Capture::load_verified(&capture_path).unwrap();
    let frame_index = *capture.frames.first().expect("capture holds a frame");
    let frame = Frame::build(&capture, frame_index).unwrap();
    let mut seen = false;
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
                    if build
                        .geometries
                        .iter()
                        .any(BuildGeometry::is_dense_geometry_format)
                    {
                        seen = true;
                    }
                }
            }
        }
    }
    assert!(seen, "capture records the dense geometry format build");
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
        "dense geometry replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "dense geometry replay is not clean:\n{replay}"
    );
    assert!(
        !replay.contains("compare unproven") && !replay.contains("logical device has been lost"),
        "dense geometry replay is not provable:\n{replay}"
    );

    let report = run_ok(
        &registry,
        &["acceleration", &capture_arg, "--frame", &frame_arg],
        "dense geometry report",
    );
    assert!(
        report.contains("structures 1\n"),
        "report misses acceleration structure:\n{report}"
    );
    assert!(
        report.contains("geometry 0 dense-geometry-format-triangles flags 0 primitives 4")
            && report.contains("data-size 256 vertices 8 max-primitive-index 102")
            && report.contains("max-geometry-index 1000 format DGF1 decoded 4"),
        "report misses dense geometry:\n{report}"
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
        "dense geometry json",
    );
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    let geometry = &parsed["structures"][0]["geometry"][0];
    assert_eq!(geometry["kind"], "dense-geometry-format-triangles");
    assert_eq!(geometry["primitives"], 4);
    assert_eq!(geometry["num_vertices"], 8);
    assert_eq!(geometry["data_size"], 256);
    assert_eq!(geometry["format"], "DGF1");
    assert_eq!(geometry["decoded"], 4);

    let obj = directory.path().join("densegeometry.obj");
    let obj_arg = obj.to_string_lossy().into_owned();
    run_ok(
        &registry,
        &[
            "acceleration",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--out",
            &obj_arg,
        ],
        "dense geometry OBJ export",
    );
    let obj = std::fs::read_to_string(&obj).unwrap();
    assert!(obj.contains("v -2 -1 0\n"), "{obj}");
    assert!(obj.contains("v 2 400 0\n"), "{obj}");
    assert_eq!(obj.lines().filter(|line| line.starts_with("f ")).count(), 4);
}
