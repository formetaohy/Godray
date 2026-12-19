#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-timeline-hardware-{name}-{}",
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
    reason.contains("timeline unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("not running")
}

#[test]
fn multi_queue_timeline_regions_capture_and_replay_hardware() {
    let directory = TempDir::new("timeline");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_timeline_probe"));
    let target = match launch(&registry, "timeline-probe", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan timeline hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("timeline probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("timeline.lcap");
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
            eprintln!("skipping Vulkan timeline hardware test: {reason}");
            return;
        }
        panic!("timeline capture failed: {reason}");
    }
    let validation = lampas(&registry, &["validate", &capture_arg]);
    let validation_text = text(&validation.stdout);
    assert!(
        validation.status.success(),
        "timeline capture validation failed:\nstdout:{validation_text}\nstderr:{}",
        text(&validation.stderr)
    );
    assert!(
        validation_text.contains("contentCapture ") && validation_text.contains("contentDedup "),
        "timeline validation must report content reuse and dedup statistics:\n{validation_text}"
    );
    let summary = lampas(&registry, &["summary", &capture_arg]);
    let summary_text = text(&summary.stdout);
    assert!(
        summary.status.success(),
        "timeline capture summary failed:\nstdout:{summary_text}\nstderr:{}",
        text(&summary.stderr)
    );
    assert!(
        summary_text.contains("contentCapture ") && summary_text.contains("contentDedup "),
        "timeline summary must report content reuse and dedup statistics:\n{summary_text}"
    );

    let mut capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let frames: Vec<u32> = capture.frames.iter().copied().take(2).collect();
    assert_eq!(frames.len(), 2, "capture must hold two frames");
    capture
        .attach_content(&capture_path, |frame_id, _, _| frames.contains(&frame_id))
        .ok();
    for &frame in &frames {
        let model = lampas_frame::Frame::build(&capture, frame)
            .unwrap_or_else(|error| panic!("frame {frame} model failed: {error}"));
        assert!(
            model.unordered.is_empty(),
            "frame {frame} left unordered accesses: {:?}",
            model.unordered
        );
        assert!(
            !model.warnings.iter().any(|warning| {
                warning.contains("unordered")
                    || warning.contains("proven")
                    || warning.contains("both access")
            }),
            "frame {frame} warnings mention unproven conflicts:\n{}",
            model.warnings.join("\n")
        );
        let copies = model
            .events
            .iter()
            .filter(|event| matches!(event.kind, lampas_frame::EventKind::Copy))
            .count();
        assert!(
            copies >= 3,
            "frame {frame} must record the three partial image region copies, saw {copies}"
        );
        let timeline_edges: usize = model
            .queues
            .iter()
            .map(|queue| queue.dependencies.len())
            .sum();
        assert!(
            timeline_edges >= 1,
            "frame {frame} must derive at least one cross-queue timeline dependency"
        );
        let copy_queues: std::collections::BTreeSet<u32> = model
            .events
            .iter()
            .filter(|event| matches!(event.kind, lampas_frame::EventKind::Copy))
            .map(|event| event.queue)
            .collect();
        assert!(
            copy_queues.len() >= 2,
            "frame {frame} must copy image regions from both queues, saw {copy_queues:?}"
        );

        let frame_arg = frame.to_string();
        let replay = lampas(
            &registry,
            &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        );
        let stdout = text(&replay.stdout);
        let stderr = text(&replay.stderr);
        assert!(
            replay.status.success(),
            "timeline replay failed for frame {frame}:\nstdout:{stdout}\nstderr:{stderr}"
        );
        assert!(
            stdout.contains("compare identical"),
            "timeline replay for frame {frame} is not identical:\nstdout:{stdout}\nstderr:{stderr}"
        );
        assert!(
            stdout.contains("validate active messages=0"),
            "timeline replay for frame {frame} raised validation errors:\nstdout:{stdout}\nstderr:{stderr}"
        );
        assert!(
            !stdout.contains("compare unproven")
                && !stdout.contains("unordered")
                && !stdout.contains("logical device has been lost"),
            "timeline replay for frame {frame} is not clean:\n{stdout}"
        );
    }
}
