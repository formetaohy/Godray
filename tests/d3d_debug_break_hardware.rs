#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use lampas_model::ContentStage;
use lampas_model::direct3d as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-debug-break-hardware-{name}-{}",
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

fn runtime_path() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("LAMPAS_D3D12_RUNTIME")
        && !value.is_empty()
    {
        let path = PathBuf::from(value);
        return path.is_file().then_some(path);
    }
    lampas_environment::configured_path(lampas_environment::Component::D3d12)
        .ok()
        .flatten()
        .filter(|path| path.is_file())
}

fn dxc() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(Some(configured)) =
        lampas_environment::configured_path(lampas_environment::Component::Dxc)
        && let Some(directory) = configured.parent()
    {
        candidates.push(directory.join("dxc.exe"));
    }
    candidates.push(PathBuf::from("dxc.exe"));
    if let Some(sdk) = std::env::var_os("VULKAN_SDK") {
        candidates.push(PathBuf::from(sdk).join("Bin").join("dxc.exe"));
    }
    for candidate in candidates {
        let output = Command::new(&candidate)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if output.is_ok_and(|status| status.success()) {
            return Some(candidate);
        }
    }
    None
}

fn compile_shader(directory: &Path) -> Result<(), String> {
    let dxc = dxc().ok_or_else(|| "dxc is not installed".to_owned())?;
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("d3d_debug_break_probe.hlsl");
    let output = directory.join("debug_break.dxil");
    let result = Command::new(&dxc)
        .arg("-T")
        .arg("cs_6_10")
        .arg("-E")
        .arg("main")
        .arg(&source)
        .arg("-Fo")
        .arg(&output)
        .output()
        .map_err(|error| format!("dxc launch failed: {error}"))?;
    if !result.status.success() {
        return Err(format!(
            "dxc does not support Shader Model 6.10: {}",
            text(&result.stderr)
        ));
    }
    Ok(())
}

fn lampas(registry: &Path, runtime: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(arguments)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_D3D12_RUNTIME", runtime)
        .output()
        .unwrap()
}

struct Target {
    registry: PathBuf,
    runtime: PathBuf,
    name: String,
}

impl Drop for Target {
    fn drop(&mut self) {
        let _ = lampas(
            &self.registry,
            &self.runtime,
            &["stop", "--target", &self.name, "--timeout", "5"],
        );
    }
}

fn output_log(registry: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(registry.join(name).join("output.log")).ok()
}

fn launch(
    registry: &Path,
    runtime: &Path,
    shaders: &Path,
    name: &str,
    probe: &Path,
) -> Result<Target, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_D3D12_RUNTIME", runtime)
        .env("LAMPAS_PROBE_D3D12_RUNTIME", runtime)
        .env("LAMPAS_PROBE_SHADER_DIR", shaders)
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
        runtime: runtime.to_path_buf(),
        name: name.to_owned(),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let output = lampas(registry, runtime, &["targets"]);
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
            return Err(format!(
                "target {name} never appeared in the registry:\n{log}"
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("debug break unsupported")
        || reason.contains("debug break pipeline unsupported")
        || reason.contains("dxc is not installed")
        || reason.contains("D3D12 runtime 1.621 not configured")
        || reason.contains("CreateDeviceFactory")
        || reason.contains("device:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
        || reason.contains("probe error:")
}

fn run_ok(registry: &Path, runtime: &Path, arguments: &[&str], label: &str) -> String {
    let output = lampas(registry, runtime, arguments);
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(
        output.status.success(),
        "{label} failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    stdout
}

fn find_resource(capture: &lampas_direct3d::file::Capture, name: &str) -> lampas_core::ObjectId {
    capture
        .resources
        .values()
        .find(|resource| resource.name == name || resource.resource.name == name)
        .map(|resource| resource.id)
        .unwrap_or_else(|| panic!("capture has no resource named {name}"))
}

#[test]
fn debug_break_pipeline_capture_replay_and_query_hardware() {
    let Some(runtime) = runtime_path() else {
        eprintln!("skipping Direct3D 12 DebugBreak hardware test: runtime not configured");
        return;
    };
    let directory = TempDir::new("debug-break");
    if let Err(reason) = compile_shader(directory.path()) {
        eprintln!("skipping Direct3D 12 DebugBreak hardware test: {reason}");
        return;
    }
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_debug_break_probe"));
    let target = match launch(&registry, &runtime, directory.path(), "debug-break", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 DebugBreak hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("DebugBreak probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("debug-break.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &runtime,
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
            eprintln!("skipping Direct3D 12 DebugBreak hardware test: {reason}");
            return;
        }
        panic!("DebugBreak capture failed: {reason}");
    }
    drop(target);

    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("DebugBreak capture load failed: {error}"));
    let support = capture
        .debug_break
        .expect("capture records Direct3D 12 DebugBreak capabilities");
    assert!(
        support.halt_supported || support.live_debugging_supported || support.cpu_supported,
        "DebugBreak capture reports no capabilities: {support:?}"
    );
    let mut default_pipeline = None;
    let mut force_nop_pipeline = None;
    for (id, pipeline) in &capture.pipelines {
        if let md::PipelineDesc::Compute(compute) = pipeline {
            if compute.flags & md::names::PIPELINE_STATE_FLAG_DEBUG_BREAK_FORCE_NOP != 0 {
                force_nop_pipeline = Some(*id);
            } else if compute.flags == 0 {
                default_pipeline = Some(*id);
            }
        }
    }
    let default_pipeline = default_pipeline.expect("capture holds the default DebugBreak pipeline");
    let force_nop_pipeline =
        force_nop_pipeline.expect("capture holds the force-NOP DebugBreak pipeline");
    let frames: Vec<u32> = capture.frames.keys().copied().collect();
    assert!(!frames.is_empty(), "capture holds no frame");
    let frame = frames[0];
    let frame_arg = frame.to_string();
    let commands: Vec<&md::Command> = capture
        .frames
        .get(&frame)
        .expect("captured frame exists")
        .commands()
        .collect();
    let first_dispatch = commands
        .iter()
        .enumerate()
        .find_map(|(index, command)| match command {
            md::Command::SetPipelineState { pipeline: Some(id) } if *id == default_pipeline => {
                Some(index as u32 + 1)
            }
            _ => None,
        })
        .expect("frame holds a default DebugBreak dispatch");
    let force_nop_dispatch = commands
        .iter()
        .enumerate()
        .find_map(|(index, command)| match command {
            md::Command::SetPipelineState { pipeline: Some(id) } if *id == force_nop_pipeline => {
                Some(index as u32 + 1)
            }
            _ => None,
        })
        .expect("frame holds a force-NOP DebugBreak dispatch");

    for (name, expected) in [
        ("debug-default-output", 0x1000u32),
        ("debug-force-nop-output", 0x1000u32),
    ] {
        let id = find_resource(&capture, name);
        let content = capture
            .content(frame, id, ContentStage::End)
            .unwrap_or_else(|| panic!("{name} has no end content"));
        assert_eq!(content.len(), 32, "{name} content size");
        let values: Vec<u32> = content
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk))
            .collect();
        for index in 0..4u32 {
            assert_eq!(values[index as usize], expected + index, "{name}[{index}]");
            assert_eq!(
                values[index as usize + 4],
                expected + index + 1,
                "{name}[{}]",
                index + 4
            );
        }
    }

    let summary = run_ok(
        &registry,
        &runtime,
        &["summary", &capture_arg],
        "DebugBreak summary",
    );
    assert!(
        summary.contains(&format!(
            "debugBreak halt={} liveDebugging={} cpu={}",
            support.halt_supported, support.live_debugging_supported, support.cpu_supported
        )),
        "summary omits DebugBreak capabilities:\n{summary}"
    );
    let summary_json = run_ok(
        &registry,
        &runtime,
        &["summary", &capture_arg, "--json"],
        "DebugBreak summary json",
    );
    let json: serde_json::Value = serde_json::from_str(&summary_json).unwrap();
    assert_eq!(json["debug_break"]["halt"], support.halt_supported);
    assert_eq!(
        json["debug_break"]["live_debugging"],
        support.live_debugging_supported
    );
    assert_eq!(json["debug_break"]["cpu"], support.cpu_supported);
    let validate = run_ok(
        &registry,
        &runtime,
        &["validate", &capture_arg],
        "DebugBreak capture validation",
    );
    assert!(
        validate.contains("debugBreak halt="),
        "validate omits DebugBreak capabilities:\n{validate}"
    );
    let pipelines = run_ok(
        &registry,
        &runtime,
        &["pipelines", &capture_arg],
        "DebugBreak pipelines",
    );
    assert!(
        pipelines.contains("flagNames=DEBUG_BREAK_FORCE_NOP"),
        "pipelines omit DebugBreak flag names:\n{pipelines}"
    );
    let draw = run_ok(
        &registry,
        &runtime,
        &[
            "draw",
            &capture_arg,
            "--frame",
            &frame_arg,
            &first_dispatch.to_string(),
        ],
        "default DebugBreak draw",
    );
    assert!(
        draw.contains("pipeline-compute") && !draw.contains("DEBUG_BREAK_FORCE_NOP"),
        "default DebugBreak draw has unexpected flags:\n{draw}"
    );
    let draw = run_ok(
        &registry,
        &runtime,
        &[
            "draw",
            &capture_arg,
            "--frame",
            &frame_arg,
            &force_nop_dispatch.to_string(),
        ],
        "force-NOP DebugBreak draw",
    );
    assert!(
        draw.contains("flagNames=DEBUG_BREAK_FORCE_NOP"),
        "force-NOP draw omits DebugBreak flag names:\n{draw}"
    );
    let reflection = run_ok(
        &registry,
        &runtime,
        &["reflection", &capture_arg],
        "DebugBreak shader reflection",
    );
    assert!(
        reflection.contains("outBuf") || reflection.contains("output"),
        "reflection omits the Shader Model 6.10 output binding:\n{reflection}"
    );
    let replay = run_ok(
        &registry,
        &runtime,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "DebugBreak replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "DebugBreak replay is not identical and clean:\n{replay}"
    );
}
