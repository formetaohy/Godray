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
    if let Err(reason) = wait_ready(&registry, &target.name) {
        if skip(&reason) {
            eprintln!("skipping Vulkan opacity micromap KHR hardware test: {reason}");
            return;
        }
        panic!("opacity micromap KHR probe failed before capture: {reason}");
    }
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

    let mut capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let mut micromaps = Vec::new();
    let mut bottom = None;
    for entry in capture.objects.iter() {
        let lampas_model::vulkan::Object::AccelerationStructure(structure) = &entry.object else {
            continue;
        };
        if structure.kind == ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR {
            micromaps.push(entry.id);
        } else if structure.kind == ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL
            && capture.acceleration_builds.contains_key(&entry.id)
        {
            bottom = Some(entry.id);
        }
    }
    micromaps.sort();
    assert_eq!(
        micromaps.len(),
        2,
        "capture holds the built and compacted opacity micromaps"
    );
    let mut compact = None;
    let mut restored = None;
    let mut serialized_source = None;
    let mut serialized_output = None;
    for operation in capture.frame_ops_for(frame) {
        let lampas_frame::FrameOp::Submit(submission) = operation else {
            continue;
        };
        for recording in &submission.command_buffers {
            let mut stream = capture.command_stream(recording.recording).unwrap();
            while let Some(command) = stream.next_command() {
                match &*command.unwrap() {
                    lampas_model::vulkan::Command::CopyAccelerationStructure {
                        destination,
                        mode: 1,
                        ..
                    } => compact = Some(*destination),
                    lampas_model::vulkan::Command::CopyMemoryToAccelerationStructure {
                        source,
                        destination,
                        ..
                    } => {
                        restored = Some(*destination);
                        serialized_source = Some(source.buffer);
                    }
                    lampas_model::vulkan::Command::CopyAccelerationStructureToMemory {
                        destination,
                        ..
                    } => serialized_output = Some(destination.buffer),
                    _ => {}
                }
            }
        }
    }
    let compact = compact.expect("frame holds the COMPACT micromap copy");
    let restored = restored.expect("frame deserializes an acceleration structure from memory");
    assert!(!micromaps.contains(&restored));
    let serialized = serialized_source.expect("frame reads a serialized acceleration structure");
    let serialized_output =
        serialized_output.expect("frame writes a serialized acceleration structure");
    assert_ne!(serialized, serialized_output);
    capture
        .attach_content(&capture_path, |candidate_frame, resource, stage| {
            candidate_frame == frame
                && resource == serialized
                && stage == lampas_model::vulkan::ContentStage::Start
        })
        .unwrap();
    let serialized_content = capture
        .resource_content(frame, serialized)
        .and_then(|content| content.start.as_ref())
        .expect("capture holds the pre-frame serialized opacity micromap bytes");
    assert!(
        matches!(
            &serialized_content.content,
            lampas_model::vulkan::Content::Buffer { data, .. } if data.iter().any(|byte| *byte != 0)
        ),
        "serialized opacity micromap bytes are non-zero"
    );
    assert!(micromaps.contains(&compact));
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
                && event.label.starts_with("CopyAccelerationStructure(mode 1)")
        }),
        "frame holds the opacity micromap compact copy"
    );
    assert!(
        model.events.iter().any(|event| {
            event.kind == EventKind::Copy
                && event
                    .label
                    .starts_with("CopyAccelerationStructureToMemory(mode 2)")
        }),
        "frame serializes an opacity micromap"
    );
    assert!(
        model.events.iter().any(|event| {
            event.kind == EventKind::Copy
                && event
                    .label
                    .starts_with("CopyMemoryToAccelerationStructure(mode 3)")
        }),
        "frame deserializes an opacity micromap"
    );
    assert!(
        model.events.iter().any(|event| {
            event.kind == EventKind::Query
                && event.label.starts_with(
                    "WriteAccelerationStructuresProperties(1 structures, type 1000150000",
                )
        }),
        "frame queries the compacted opacity micromap size"
    );
    let frame_arg = frame.to_string();
    assert!(
        capture.objects.iter().any(|entry| {
            matches!(
                &entry.object,
                lampas_model::vulkan::Object::QueryPool(pool)
                    if pool.kind == lampas_model::vulkan::QueryKind::AccelerationStructureProperties
                        && pool.query_type == 1_000_150_000
            )
        }),
        "query pool is not classified as acceleration structure properties"
    );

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
        replay.contains("queries verified=1"),
        "opacity micromap KHR compacted size query was not verified:\n{replay}"
    );
    assert!(
        replay.contains("compare relocated="),
        "opacity micromap KHR serialized OMM block relocation was not exercised:\n{replay}"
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
                && line.contains(&format!("array {}@0", compact.raw()))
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
