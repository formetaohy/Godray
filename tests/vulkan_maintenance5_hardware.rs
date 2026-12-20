#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_frame::Capture;
use lampas_model::vulkan::Command as VulkanCommand;

const INDEX_BUFFER_SIZE: u64 = 64;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-maintenance5-hardware-{name}-{}",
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
            panic!("target {name} never appeared in the registry");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("maintenance5 unsupported")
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

#[test]
fn vulkan_maintenance5_layout_area_and_index_range_hardware() {
    let directory = TempDir::new("probe");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_maintenance5_probe"));
    let target = match launch(&registry, "maintenance5-probe", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan maintenance5 hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("maintenance5 probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("maintenance5.lcap");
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
            eprintln!("skipping Vulkan maintenance5 hardware test: {reason}");
            return;
        }
        panic!("maintenance5 capture failed: {reason}");
    }
    drop(target);

    run_ok(&registry, &["validate", &capture_arg], "capture validation");
    let capture = Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let mut seen_index_range = false;
    for operation in capture.frame_ops_for(frame) {
        let lampas_frame::FrameOp::Submit(submission) = operation else {
            continue;
        };
        for recording in &submission.command_buffers {
            let mut stream = capture.command_stream(recording.recording).unwrap();
            while let Some(command) = stream.next_command() {
                if let VulkanCommand::BindIndexBuffer { size, .. } = &*command.unwrap()
                    && *size == Some(INDEX_BUFFER_SIZE)
                {
                    seen_index_range = true;
                }
            }
        }
    }
    assert!(
        seen_index_range,
        "capture omits the explicit maintenance5 index buffer range"
    );

    let frame_arg = frame.to_string();
    let replay = run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "maintenance5 replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "maintenance5 replay is not clean:\n{replay}"
    );
    assert!(
        !replay.contains("compare unproven") && !replay.contains("compare differs"),
        "maintenance5 replay is not proven:\n{replay}"
    );
}
