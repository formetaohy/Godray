#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-presentation-hardware-{name}-{}",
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

fn glslang() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("glslangValidator")];
    if let Some(sdk) = std::env::var_os("VULKAN_SDK") {
        candidates.push(PathBuf::from(sdk).join("Bin").join("glslangValidator.exe"));
    }
    candidates.into_iter().find(|candidate| {
        Command::new(candidate)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    })
}

fn compile_shader(directory: &Path) -> Result<PathBuf, String> {
    let glslang = glslang().ok_or_else(|| "glslangValidator is not installed".to_owned())?;
    let output = directory.join("presentation.spv");
    let result = Command::new(glslang)
        .arg("-S")
        .arg("comp")
        .arg("tests/fixtures/presentation_probe.comp.glsl")
        .arg("-o")
        .arg(&output)
        .arg("--target-env")
        .arg("vulkan1.2")
        .output()
        .unwrap();
    if !result.status.success() {
        return Err(format!("glslangValidator failed: {}", text(&result.stderr)));
    }
    Ok(output)
}

fn launch(registry: &Path, name: &str, probe: &Path, shader: &Path) -> Result<Target, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "vulkan", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER", shader)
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
    reason.contains("presentation unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("glslangValidator")
        || reason.contains("not running")
}

#[test]
fn vulkan_presentation_extensions_capture_replay_and_report_hardware() {
    let directory = TempDir::new("presentation");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let shader = match compile_shader(directory.path()) {
        Ok(shader) => shader,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan presentation hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("presentation shader compile failed: {reason}"),
    };
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_presentation_probe"));
    let target = match launch(&registry, "presentation-probe", &probe, &shader) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan presentation hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("presentation probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("presentation.lcap");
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
            eprintln!("skipping Vulkan presentation hardware test: {reason}");
            return;
        }
        panic!("presentation capture failed: {reason}");
    }
    let validation = lampas(&registry, &["validate", &capture_arg]);
    assert!(
        validation.status.success(),
        "presentation capture validation failed:\nstdout:{}\nstderr:{}",
        text(&validation.stdout),
        text(&validation.stderr)
    );
    let timing = lampas(&registry, &["timing", &capture_arg]);
    let timing_text = text(&timing.stdout);
    assert!(
        timing.status.success(),
        "presentation timing failed:\nstdout:{timing_text}\nstderr:{}",
        text(&timing.stderr)
    );
    assert!(
        timing_text.contains("latency-mode swapchain=#"),
        "timing must report latency sleep mode:\n{timing_text}"
    );
    assert!(
        timing_text.contains("latency-marker swapchain=#")
            && timing_text.contains("marker=simulation-start"),
        "timing must report latency markers:\n{timing_text}"
    );
    assert!(
        timing_text.contains("latency-timings swapchain=#"),
        "timing must report latency timings:\n{timing_text}"
    );
    let events = lampas(&registry, &["events", &capture_arg, "--draws"]);
    let events_text = text(&events.stdout);
    let event = events_text
        .lines()
        .find_map(|line| {
            let mut tokens = line.split_whitespace();
            let id = tokens.next()?.parse::<u32>().ok()?;
            let _depth = tokens.next()?;
            (tokens.next()? == "dispatch").then_some(id)
        })
        .unwrap_or_else(|| panic!("no dispatch event found:\n{events_text}"));
    let event_arg = event.to_string();
    let draw = lampas(&registry, &["draw", &capture_arg, &event_arg]);
    let draw_text = text(&draw.stdout);
    assert!(
        draw.status.success(),
        "presentation draw failed:\nstdout:{draw_text}\nstderr:{}",
        text(&draw.stderr)
    );
    assert!(
        draw_text.contains("override ") && draw_text.contains("occupancyPriority=0.75/0.25"),
        "draw state must report compute occupancy priority:\n{draw_text}"
    );
    let replay = lampas(&registry, &["replay", &capture_arg, "--validate"]);
    let replay_stdout = text(&replay.stdout);
    let replay_stderr = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "presentation replay failed:\nstdout:{replay_stdout}\nstderr:{replay_stderr}"
    );
    assert!(
        replay_stdout.contains("compare identical"),
        "presentation replay must compare identical:\n{replay_stdout}\n{replay_stderr}"
    );
    let replay_json = lampas(&registry, &["replay", &capture_arg, "--validate", "--json"]);
    assert!(
        replay_json.status.success(),
        "presentation json replay failed:\nstdout:{}\nstderr:{}",
        text(&replay_json.stdout),
        text(&replay_json.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&replay_json.stdout)
        .unwrap_or_else(|error| panic!("invalid replay json: {error}"));
    assert_eq!(parsed["api"], "Vulkan");
    assert_eq!(parsed["compare"]["state"], "identical");
    assert_eq!(parsed["compare"]["differing_bytes"], 0);
    assert!(parsed["compare"]["resources"].as_u64().unwrap() > 0);
    assert_eq!(
        parsed["compare"]["differences"].as_array().unwrap().len(),
        0
    );
    assert_eq!(parsed["validation"]["errors"], 0);
    assert!(parsed["warnings"].is_array());
}
