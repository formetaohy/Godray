mod common;

pub use common::TempDir;
use common::{lampas, text};

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub fn run_ok(registry: &Path, arguments: &[&str], label: &str) -> String {
    let output = lampas(registry, arguments);
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(
        output.status.success(),
        "{label} failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    stdout
}

#[derive(Debug)]
pub enum LaunchFailure {
    Unsupported(String),
    Failed(String),
}

pub struct Target {
    registry: PathBuf,
    pub name: String,
}

fn output_log(registry: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(registry.join(name).join("output.log")).ok()
}

fn log_tail(log: &str) -> String {
    let lines: Vec<&str> = log.lines().collect();
    lines[lines.len().saturating_sub(40)..].join("\n")
}

fn unsupported_probe_error(line: &str) -> bool {
    let Some(reason) = line.trim().strip_prefix("probe error: ") else {
        return false;
    };
    reason.contains("unsupported")
        || reason.starts_with("vulkan loader: ")
        || reason.starts_with("vkCreateInstance: ")
        || reason.starts_with("vkCreateDevice: ")
        || reason.starts_with("vkCreateWin32SurfaceKHR: ")
        || reason.starts_with("surface formats: ")
        || reason.starts_with("surface capabilities: ")
        || reason.starts_with("device: ")
        || reason.starts_with("dxgi factory: ")
        || reason.starts_with("swapchain: ")
        || reason.starts_with("D3D12 runtime 1.621 not configured")
}

fn probe_failure(log: Option<&str>) -> Option<LaunchFailure> {
    let log = log?;
    let line = log
        .lines()
        .find(|line| line.contains("probe error: "))?
        .trim();
    Some(if unsupported_probe_error(line) {
        LaunchFailure::Unsupported(line.to_owned())
    } else {
        LaunchFailure::Failed(format!("probe failed: {line}\n{}", log_tail(log)))
    })
}

pub fn launch_env(
    registry: &Path,
    api: &str,
    name: &str,
    probe: &str,
    arguments: &[&str],
    environment: &[(&str, &str)],
) -> Result<Target, LaunchFailure> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", api, "--"])
        .arg(env!("CARGO_BIN_EXE_lampas-probe"))
        .arg(probe)
        .args(arguments)
        .envs(environment.iter().copied())
        .env("LAMPAS_TARGET_DIR", registry)
        .output()
        .unwrap();
    if !output.status.success() {
        return Err(LaunchFailure::Failed(format!(
            "launch failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        )));
    }
    let target = Target {
        registry: registry.to_path_buf(),
        name: name.to_owned(),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let log = output_log(registry, name);
        if let Some(failure) = probe_failure(log.as_deref()) {
            return Err(failure);
        }
        let output = lampas(registry, &["targets"]);
        if text(&output.stdout).contains(&format!("target {name} pid ")) {
            let settle = Instant::now() + Duration::from_millis(250);
            while Instant::now() < settle {
                let log = output_log(registry, name);
                if let Some(failure) = probe_failure(log.as_deref()) {
                    return Err(failure);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            let output = lampas(registry, &["targets"]);
            if text(&output.stdout).contains(&format!("target {name} pid ")) {
                return Ok(target);
            }
            if let Some(failure) = probe_failure(output_log(registry, name).as_deref()) {
                return Err(failure);
            }
            let log = output_log(registry, name).unwrap_or_default();
            return Err(LaunchFailure::Failed(format!(
                "target {name} exited before capture:\n{}",
                log_tail(&log)
            )));
        }
        if Instant::now() >= deadline {
            let log = log.unwrap_or_default();
            return Err(LaunchFailure::Failed(format!(
                "target {name} never appeared in the registry:\n{}",
                log_tail(&log)
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn launch_or_skip(
    registry: &Path,
    api: &str,
    name: &str,
    probe: &str,
    arguments: &[&str],
    environment: &[(&str, &str)],
) -> Option<Target> {
    match launch_env(registry, api, name, probe, arguments, environment) {
        Ok(target) => Some(target),
        Err(LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping {name} hardware test: {reason}");
            None
        }
        Err(LaunchFailure::Failed(reason)) => panic!("{name} probe launch failed: {reason}"),
    }
}

pub fn launch_required(
    registry: &Path,
    api: &str,
    name: &str,
    probe: &str,
    arguments: &[&str],
    environment: &[(&str, &str)],
) -> Target {
    match launch_env(registry, api, name, probe, arguments, environment) {
        Ok(target) => target,
        Err(LaunchFailure::Unsupported(reason)) => {
            panic!("{probe} probe unexpectedly unsupported: {reason}")
        }
        Err(LaunchFailure::Failed(reason)) => panic!("{probe} probe launch failed: {reason}"),
    }
}

impl Target {
    pub fn capture_or_skip(&self, path: &Path, frames: u32, timeout: u32) -> bool {
        match self.try_capture(path, frames, timeout) {
            Ok(_) => true,
            Err(LaunchFailure::Unsupported(reason)) => {
                eprintln!("skipping {} capture: {reason}", self.name);
                false
            }
            Err(LaunchFailure::Failed(message)) => {
                panic!("{} capture failed: {message}", self.name)
            }
        }
    }

    pub fn capture_required(&self, path: &Path, frames: u32, timeout: u32) -> String {
        self.try_capture(path, frames, timeout)
            .unwrap_or_else(|failure| match failure {
                LaunchFailure::Unsupported(reason) => {
                    panic!("{} capture unexpectedly unsupported: {reason}", self.name)
                }
                LaunchFailure::Failed(message) => {
                    panic!("{} capture failed: {message}", self.name)
                }
            })
    }

    pub fn try_capture(
        &self,
        path: &Path,
        frames: u32,
        timeout: u32,
    ) -> Result<String, LaunchFailure> {
        let path = path.to_string_lossy().into_owned();
        let frames = frames.to_string();
        let timeout = timeout.to_string();
        let output = lampas(
            &self.registry,
            &[
                "capture",
                "--target",
                &self.name,
                "--frames",
                &frames,
                "--timeout",
                &timeout,
                "--out",
                &path,
            ],
        );
        let stdout = text(&output.stdout);
        let stderr = text(&output.stderr);
        if output.status.success() {
            return Ok(stdout);
        }
        let log = output_log(&self.registry, &self.name).unwrap_or_default();
        if let Some(failure) = probe_failure(Some(&log)) {
            return Err(match failure {
                LaunchFailure::Unsupported(reason) => LaunchFailure::Unsupported(reason),
                LaunchFailure::Failed(message) => LaunchFailure::Failed(format!(
                    "{message}\ncapture stdout:{stdout}\nstderr:{stderr}"
                )),
            });
        }
        Err(LaunchFailure::Failed(format!(
            "capture failed:\nstdout:{stdout}\nstderr:{stderr}\n{}",
            log_tail(&log)
        )))
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        let _ = lampas(
            &self.registry,
            &["stop", "--target", &self.name, "--timeout", "5"],
        );
    }
}
