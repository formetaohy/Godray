#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_model::ContentStage;
use lampas_model::vulkan::{Content, Object};

const BUFFER_SIZE: u64 = 256 * 1024;
const CHANGED_INDEX: usize = 17_000;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-host-write-hardware-{name}-{}",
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

fn launch(
    registry: &Path,
    name: &str,
    probe: &Path,
    probe_arguments: &[&str],
) -> Result<Target, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "vulkan", "--"])
        .arg(probe)
        .args(probe_arguments)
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
            panic!("target {name} never appeared in the registry");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("host write unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("probe error:")
        || reason.contains("not running")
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

fn pattern_word(index: usize, alternate: bool) -> u32 {
    let base = (index as u32).wrapping_mul(0x9E37_79B9) ^ 0x1234_5678;
    if alternate && index == CHANGED_INDEX {
        base ^ 0xFFFF_FFFF
    } else {
        base
    }
}

fn buffer_bytes(
    capture: &Capture,
    frame: u32,
    resource: ObjectId,
    stage: ContentStage,
) -> Option<Vec<u8>> {
    let snapshot = capture.resource_content(frame, resource)?.at(stage)?;
    match &snapshot.content {
        Content::Buffer { data, .. } => Some(data.clone()),
        _ => None,
    }
}

#[test]
fn vulkan_host_write_between_frames_capture_replay_hardware() {
    let directory = TempDir::new("between");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas-probe"));
    let target = match launch(&registry, "host-write-probe", &probe, &["vk_host_write"]) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan host write hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("host write probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("host-write.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &[
            "capture",
            "--target",
            &target.name,
            "--frames",
            "2",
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
            eprintln!("skipping Vulkan host write hardware test: {reason}");
            return;
        }
        panic!("host write capture failed: {reason}");
    }
    drop(target);

    run_ok(&registry, &["validate", &capture_arg], "capture validation");
    let mut capture = Capture::load_verified(&capture_path).unwrap();
    let frames: Vec<u32> = capture.frames.iter().copied().take(2).collect();
    assert_eq!(frames.len(), 2, "capture must hold two frames");
    let (first_frame, second_frame) = (frames[0], frames[1]);
    capture
        .attach_content(&capture_path, |frame, _, _| frames.contains(&frame))
        .unwrap();

    let mut buffers: Vec<ObjectId> = capture
        .objects
        .iter()
        .filter_map(|entry| match &entry.object {
            Object::Buffer(buffer) if buffer.size == BUFFER_SIZE => Some(entry.id),
            _ => None,
        })
        .collect();
    buffers.sort();
    assert_eq!(buffers.len(), 2, "probe owns the input and output buffers");

    let mut input = None;
    let mut output = None;
    for resource in buffers {
        let start = buffer_bytes(&capture, second_frame, resource, ContentStage::Start)
            .expect("frame start buffer content");
        let end = buffer_bytes(&capture, second_frame, resource, ContentStage::End)
            .expect("frame end buffer content");
        if start == end {
            input = Some(resource);
        } else {
            output = Some(resource);
        }
    }
    let input = input.expect("read-only input buffer keeps its start content at frame end");
    let output = output.expect("written output buffer changes during the frame");

    let first_start = buffer_bytes(&capture, first_frame, input, ContentStage::Start)
        .expect("first frame input start");
    let first_input_end = buffer_bytes(&capture, first_frame, input, ContentStage::End)
        .expect("first frame input end");
    let first_output_end = buffer_bytes(&capture, first_frame, output, ContentStage::End)
        .expect("first frame output end");
    let second_input_start = buffer_bytes(&capture, second_frame, input, ContentStage::Start)
        .expect("second frame input start");
    let second_input_end = buffer_bytes(&capture, second_frame, input, ContentStage::End)
        .expect("second frame input end");
    let second_output_start = buffer_bytes(&capture, second_frame, output, ContentStage::Start)
        .expect("second frame output start");
    let second_output_end = buffer_bytes(&capture, second_frame, output, ContentStage::End)
        .expect("second frame output end");

    assert_eq!(first_start.len(), BUFFER_SIZE as usize);
    assert_eq!(
        first_input_end, first_start,
        "input stays unchanged through the first frame"
    );
    assert_eq!(
        first_output_end, first_start,
        "first frame output copies the input"
    );
    assert_eq!(
        second_input_start, second_input_end,
        "second frame input keeps its host-written start content"
    );
    assert_eq!(
        second_output_start, first_start,
        "second frame output starts with the first frame result"
    );
    assert_eq!(
        second_output_end, second_input_start,
        "second frame output copies the host-written input"
    );
    assert_ne!(
        second_input_start, first_start,
        "the host write changed frame two input"
    );

    let phase_value = u32::from_le_bytes(
        first_start[CHANGED_INDEX * 4..CHANGED_INDEX * 4 + 4]
            .try_into()
            .unwrap(),
    );
    let alternate = if phase_value == pattern_word(CHANGED_INDEX, false) {
        false
    } else if phase_value == pattern_word(CHANGED_INDEX, true) {
        true
    } else {
        panic!("first frame input carries unexpected word {phase_value:#x}");
    };
    for (index, chunk) in first_start.as_chunks::<4>().0.iter().enumerate() {
        let expected = pattern_word(index, alternate).to_le_bytes();
        assert_eq!(chunk, &expected, "first frame input word {index}");
    }
    for (index, chunk) in second_input_start.as_chunks::<4>().0.iter().enumerate() {
        let expected = pattern_word(index, !alternate).to_le_bytes();
        assert_eq!(chunk, &expected, "second frame input word {index}");
    }

    let raw_path = directory.path().join("second-start.raw");
    let raw_arg = raw_path.to_string_lossy().into_owned();
    let frame_arg = second_frame.to_string();
    let resource_arg = input.raw().to_string();
    run_ok(
        &registry,
        &[
            "content",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--resource",
            &resource_arg,
            "--stage",
            "start",
            "--out",
            &raw_arg,
        ],
        "second frame input export",
    );
    assert_eq!(
        std::fs::read(&raw_path).unwrap(),
        second_input_start,
        "exported frame two start content matches the host write"
    );

    for frame in &frames {
        let frame_arg = frame.to_string();
        let replay = run_ok(
            &registry,
            &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
            "host write replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "host write frame {frame} replay is not clean:\n{replay}"
        );
        assert!(
            !replay.contains("compare unproven") && !replay.contains("compare differs"),
            "host write frame {frame} replay is not proven:\n{replay}"
        );
    }
}
