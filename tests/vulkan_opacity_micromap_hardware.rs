#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_frame::EventKind;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-opacity-micromap-hardware-{name}-{}",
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

fn skip(reason: &str) -> bool {
    reason.contains("opacity micromap unsupported")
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
fn opacity_micromap_capture_replay_query_and_obj_hardware() {
    let directory = TempDir::new("omm");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_opacity_micromap_probe"));
    let target = match launch(&registry, "opacity-micromap", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan opacity micromap hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("opacity micromap probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("opacity-micromap.lcap");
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
            eprintln!("skipping Vulkan opacity micromap hardware test: {reason}");
            return;
        }
        panic!("opacity micromap capture failed: {reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");

    let capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let micromap_id = capture
        .objects
        .iter()
        .find_map(|entry| match entry.object {
            lampas_model::vulkan::Object::Micromap(_) => Some(entry.id),
            _ => None,
        })
        .expect("capture holds an opacity micromap");
    assert!(
        capture.micromap_builds.contains_key(&micromap_id),
        "capture records the micromap build"
    );
    let model = lampas_frame::Frame::build(&capture, frame).unwrap();
    let micromap_event = model
        .events
        .iter()
        .find(|event| event.kind == EventKind::Copy && event.label.starts_with("BuildMicromaps("))
        .expect("frame holds the micromap build event");
    let acceleration_event = model
        .events
        .iter()
        .find(|event| {
            event.kind == EventKind::Copy && event.label.starts_with("BuildAccelerationStructures(")
        })
        .expect("frame holds the acceleration structure build event");
    let frame_arg = frame.to_string();

    let replay = run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "opacity micromap replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "opacity micromap replay is not clean:\n{replay}"
    );
    assert!(
        !replay.contains("compare unproven")
            && !replay.contains("unordered")
            && !replay.contains("logical device has been lost"),
        "opacity micromap replay is not clean:\n{replay}"
    );

    let report = run_ok(
        &registry,
        &["acceleration", &capture_arg, "--frame", &frame_arg],
        "opacity micromap report",
    );
    assert!(
        report.starts_with(&format!("frame {frame} structures 2\n")),
        "{report}"
    );
    let micromap_line = report
        .lines()
        .find(|line| line.contains(" kind opacity-micromap "))
        .expect("report lists the opacity micromap");
    assert!(
        micromap_line.contains(&format!(
            "structure {} offset 0 kind opacity-micromap flags 1 event {} geometries 0 instances 0 primitives 0",
            micromap_id.raw(),
            micromap_event.id.raw()
        )),
        "{report}"
    );
    let bottom_line = report
        .lines()
        .find(|line| line.contains(" kind bottom "))
        .expect("report lists the bottom-level acceleration structure");
    assert!(
        bottom_line.contains(&format!("event {}", acceleration_event.id.raw()))
            && bottom_line.contains("geometries 1 instances 0 primitives 1"),
        "{report}"
    );
    assert!(
        report.contains("geometry 0 omm-triangles flags 0 primitives 1"),
        "{report}"
    );
    assert!(
        report.contains("format R32G32B32_SFLOAT stride 12")
            && report.contains("indices - index-format - primitive-offset 0 first-vertex 0 transform - indirect 0 keyframes 1"),
        "{report}"
    );
    assert!(
        report.lines().any(|line| {
            line.contains("geometry 0 omm indices ")
                && line.contains("index-format U32_UINT base 0 array ")
                && line.contains(&format!("array {}@0", micromap_id.raw()))
        }),
        "{report}"
    );

    let obj = directory.path().join("omm.obj");
    let obj_arg = obj.to_string_lossy().into_owned();
    let exported = run_ok(
        &registry,
        &[
            "acceleration",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--out",
            &obj_arg,
        ],
        "opacity micromap obj export",
    );
    assert!(exported.contains("wrote "), "{exported}");
    let text = std::fs::read_to_string(&obj).unwrap();
    assert!(
        text.contains("v -1 -1 0\n")
            && text.contains("v 1 -1 0\n")
            && text.contains("v 0 1 0\n")
            && text.contains("f 1 2 3\n"),
        "{text}"
    );
}
