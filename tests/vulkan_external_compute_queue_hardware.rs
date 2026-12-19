#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-external-compute-queue-hardware-{name}-{}",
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
    let deadline = Instant::now() + Duration::from_secs(15);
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
    reason.contains("external compute queue unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("vkCreateSwapchainKHR")
        || reason.contains("not running")
}

#[test]
fn vulkan_external_compute_queue_capture_replay_and_report_hardware() {
    let directory = TempDir::new("queue");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_external_compute_queue_probe"));
    let target = match launch(&registry, "external-compute-queue-probe", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan external compute queue hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("external compute queue probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("external-compute-queue.lcap");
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
            eprintln!("skipping Vulkan external compute queue hardware test: {reason}");
            return;
        }
        panic!("external compute queue capture failed: {reason}");
    }
    let validation = lampas(&registry, &["validate", &capture_arg]);
    assert!(
        validation.status.success(),
        "external compute queue capture validation failed:\nstdout:{}\nstderr:{}",
        text(&validation.stdout),
        text(&validation.stderr)
    );
    let summary = lampas(&registry, &["summary", &capture_arg]);
    let summary_text = text(&summary.stdout);
    assert!(
        summary.status.success() && summary_text.contains("externalComputeQueue dataSize="),
        "summary must report external compute queue properties:\n{summary_text}\nstderr:{}",
        text(&summary.stderr)
    );
    let resources = lampas(&registry, &["resources", &capture_arg]);
    let resources_text = text(&resources.stdout);
    assert!(
        resources.status.success()
            && resources_text.contains("external_compute_queue")
            && resources_text.contains("preferredQueue="),
        "resources must report the external compute queue:\n{resources_text}\nstderr:{}",
        text(&resources.stderr)
    );
    let events = lampas(&registry, &["events", &capture_arg]);
    let events_text = text(&events.stdout);
    assert!(
        events.status.success() && events_text.contains("Read external compute queue"),
        "events must report external compute queue data reads:\n{events_text}\nstderr:{}",
        text(&events.stderr)
    );
    let replay = lampas(&registry, &["replay", &capture_arg, "--validate"]);
    let replay_stdout = text(&replay.stdout);
    let replay_stderr = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "external compute queue replay failed:\nstdout:{replay_stdout}\nstderr:{replay_stderr}"
    );
    assert!(
        replay_stdout.contains("compare identical"),
        "external compute queue replay must compare identical:\n{replay_stdout}\n{replay_stderr}"
    );
}
