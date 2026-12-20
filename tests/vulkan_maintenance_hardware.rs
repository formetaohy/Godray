#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_frame::Capture;
use lampas_model::vulkan::Command as VulkanCommand;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-maintenance-hardware-{name}-{}",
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
    reason.contains("maintenance unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("vkCreateWin32SurfaceKHR")
        || reason.contains("surface formats")
        || reason.contains("surface capabilities")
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
fn vulkan_maintenance_features_capture_replay_hardware() {
    let directory = TempDir::new("probe");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_maintenance_probe"));
    let target = match launch(&registry, "maintenance-probe", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan maintenance hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("maintenance probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("maintenance.lcap");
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
            eprintln!("skipping Vulkan maintenance hardware test: {reason}");
            return;
        }
        panic!("maintenance capture failed: {reason}");
    }
    drop(target);

    run_ok(&registry, &["validate", &capture_arg], "capture validation");
    let capture = Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let mut saw_reset_pool = false;
    let mut saw_empty_event = false;
    let mut saw_asymmetric_event = false;
    let mut saw_slice_barrier = false;
    let mut saw_combined_slice_barrier = false;
    for entry in capture.objects.iter() {
        if let lampas_model::vulkan::Object::QueryPool(pool) = &entry.object
            && pool.flags & 1 != 0
        {
            saw_reset_pool = true;
        }
    }
    for operation in capture.frame_ops_for(frame) {
        let lampas_frame::FrameOp::Submit(submission) = operation else {
            continue;
        };
        for recording in &submission.command_buffers {
            let mut stream = capture.command_stream(recording.recording).unwrap();
            while let Some(command) = stream.next_command() {
                match &*command.unwrap() {
                    VulkanCommand::SetEvent {
                        dependency, sync2, ..
                    } if *sync2 => match dependency {
                        Some(dependency) if dependency.dependency_flags & 0x40 != 0 => {
                            saw_asymmetric_event = true;
                        }
                        Some(dependency)
                            if dependency.dependency_flags == 0
                                && dependency.memory_barriers.is_empty()
                                && dependency.buffer_barriers.is_empty()
                                && dependency.image_barriers.is_empty() =>
                        {
                            saw_empty_event = true;
                        }
                        _ => {}
                    },
                    VulkanCommand::Barrier {
                        sync2,
                        image_barriers,
                        ..
                    } if *sync2 => {
                        for barrier in image_barriers {
                            if barrier.range.base_array_layer == 1 && barrier.range.layer_count == 1
                            {
                                saw_slice_barrier = true;
                            }
                            if barrier.range.base_array_layer == 0 && barrier.range.layer_count == 2
                            {
                                saw_combined_slice_barrier = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    assert!(saw_reset_pool, "capture omits the query pool reset flag");
    assert!(
        saw_empty_event,
        "capture omits the empty dependency SetEvent2"
    );
    assert!(
        saw_asymmetric_event,
        "capture omits the asymmetric event dependency flag"
    );
    assert!(
        saw_slice_barrier,
        "capture omits single-slice image barriers"
    );
    assert!(
        saw_combined_slice_barrier,
        "capture omits combined slice image barriers"
    );

    let frame_arg = frame.to_string();
    let replay = run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "maintenance replay",
    );
    assert!(
        replay.contains("validate active messages=0"),
        "maintenance replay raised validation errors:\n{replay}"
    );
    assert!(
        !replay.contains("compare differs"),
        "maintenance replay differs:\n{replay}"
    );
}
