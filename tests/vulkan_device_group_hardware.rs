#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-device-group-hardware-{name}-{}",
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
            return Err(format!("target {name} never appeared:\n{log}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("device group unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("vkGetDeviceGroupSurfacePresentModes")
        || reason.contains("vkCreateSwapchainKHR")
        || reason.contains("not running")
        || reason.contains("vkAcquireNextImage")
}

#[test]
fn vulkan_device_group_capture_replay_and_report_hardware() {
    let directory = TempDir::new("capture");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_device_group_probe"));
    let target = match launch(&registry, "device-group-probe", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan device group hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("device group probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("device-group.lcap");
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
            eprintln!("skipping Vulkan device group hardware test: {reason}");
            return;
        }
        panic!("device group capture failed: {reason}");
    }
    let validation = lampas(&registry, &["validate", &capture_arg]);
    assert!(
        validation.status.success(),
        "device group capture validation failed:\nstdout:{}\nstderr:{}",
        text(&validation.stdout),
        text(&validation.stderr)
    );
    let summary = lampas(&registry, &["summary", &capture_arg]);
    let summary_text = text(&summary.stdout);
    assert!(
        summary.status.success(),
        "device group summary failed:\nstdout:{summary_text}\nstderr:{}",
        text(&summary.stderr)
    );
    assert!(
        summary_text.contains("deviceGroup physical=["),
        "summary must report device group creation:\n{summary_text}"
    );
    let resources = lampas(&registry, &["resources", &capture_arg]);
    let resources_text = text(&resources.stdout);
    assert!(
        resources.status.success(),
        "device group resources failed:\nstdout:{resources_text}\nstderr:{}",
        text(&resources.stderr)
    );
    assert_eq!(
        resources_text.matches("bindDevices=[0]").count(),
        2,
        "resources must report device group memory bindings for the buffer and image:\n{resources_text}"
    );
    let replay = lampas(&registry, &["replay", &capture_arg, "--validate"]);
    let replay_stdout = text(&replay.stdout);
    let replay_stderr = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "device group replay failed:\nstdout:{replay_stdout}\nstderr:{replay_stderr}"
    );
    assert!(
        replay_stdout.contains("compare identical"),
        "device group replay must compare identical:\n{replay_stdout}\n{replay_stderr}"
    );
    assert!(
        !replay_stderr.contains("VUID"),
        "device group replay must be validation clean:\n{replay_stderr}"
    );
}
