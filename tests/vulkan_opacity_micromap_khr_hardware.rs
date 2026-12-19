#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_frame::EventKind;

const ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL: u32 = 1;
const ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR: u32 = 1_000_623_000;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-opacity-micromap-khr-hardware-{name}-{}",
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
fn opacity_micromap_khr_capture_replay_query_and_obj_hardware() {
    let directory = TempDir::new("omm");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_opacity_micromap_khr_probe"));
    let target = match launch(&registry, "opacity-micromap-khr", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan opacity micromap KHR hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("opacity micromap KHR probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("opacity-micromap-khr.lcap");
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
            eprintln!("skipping Vulkan opacity micromap KHR hardware test: {reason}");
            return;
        }
        panic!("opacity micromap KHR capture failed: {reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");

    let capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let mut micromaps = Vec::new();
    let mut bottom = None;
    for entry in capture.objects.iter() {
        let lampas_model::vulkan::Object::AccelerationStructure(structure) = &entry.object else {
            continue;
        };
        if structure.kind == ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR {
            micromaps.push(entry.id);
        } else if structure.kind == ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL {
            bottom = Some(entry.id);
        }
    }
    micromaps.sort();
    assert_eq!(
        micromaps.len(),
        2,
        "capture holds the built and cloned opacity micromaps"
    );
    let bottom = bottom.expect("capture holds the bottom-level acceleration structure");
    assert!(
        capture.acceleration_builds.contains_key(&bottom),
        "capture records the bottom-level acceleration structure build"
    );
    let model = lampas_frame::Frame::build(&capture, frame).unwrap();
    let acceleration_events = model
        .events
        .iter()
        .filter(|event| {
            event.kind == EventKind::Copy && event.label.starts_with("BuildAccelerationStructures(")
        })
        .count();
    assert!(
        acceleration_events >= 2,
        "frame holds the opacity micromap and bottom-level builds"
    );
    assert!(
        model.events.iter().any(|event| {
            event.kind == EventKind::Copy
                && event.label.starts_with("CopyAccelerationStructure(mode 0)")
        }),
        "frame holds the opacity micromap clone copy"
    );
    let frame_arg = frame.to_string();

    let replay = run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "opacity micromap KHR replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "opacity micromap KHR replay is not clean:\n{replay}"
    );
    assert!(
        !replay.contains("compare unproven")
            && !replay.contains("unordered")
            && !replay.contains("logical device has been lost"),
        "opacity micromap KHR replay is not clean:\n{replay}"
    );

    let report = run_ok(
        &registry,
        &["acceleration", &capture_arg, "--frame", &frame_arg],
        "opacity micromap KHR report",
    );
    assert!(
        report.starts_with(&format!("frame {frame} structures 2\n")),
        "{report}"
    );
    let micromap_line = report
        .lines()
        .find(|line| line.contains(" kind opacity-micromap "))
        .expect("report lists the opacity micromap acceleration structure");
    let built_omm = micromaps
        .iter()
        .copied()
        .find(|id| micromap_line.contains(&format!("structure {id} ")))
        .expect("report names one of the captured opacity micromaps");
    let copied_omm = micromaps
        .iter()
        .copied()
        .find(|id| *id != built_omm)
        .expect("capture holds the cloned opacity micromap");
    assert!(
        micromap_line.contains(&format!(
            "structure {built_omm} offset 0 kind opacity-micromap flags 4 event "
        )) && micromap_line.contains(" geometries 0 instances 0 primitives 0"),
        "{report}"
    );
    let bottom_line = report
        .lines()
        .find(|line| line.contains(" kind bottom "))
        .expect("report lists the bottom-level acceleration structure");
    assert!(
        bottom_line.contains(&format!(
            "structure {bottom} offset 0 kind bottom flags 4 event "
        )) && bottom_line.contains("geometries 1 instances 0 primitives 1"),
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
                && line.contains(&format!("array {}@0", copied_omm.raw()))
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
        "opacity micromap KHR obj export",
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
