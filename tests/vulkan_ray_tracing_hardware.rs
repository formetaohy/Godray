#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use lampas_frame::EventKind;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-ray-tracing-hardware-{name}-{}",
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

fn glslang() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("glslangValidator")];
    if let Some(sdk) = std::env::var_os("VULKAN_SDK") {
        candidates.push(PathBuf::from(sdk).join("Bin").join("glslangValidator.exe"));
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

fn compile_raygen(directory: &Path) -> Result<(), String> {
    let Some(glslang) = glslang() else {
        return Err("glslangValidator is not installed".to_owned());
    };
    let output = directory.join("raygen.spv");
    let status = Command::new(glslang)
        .arg("-S")
        .arg("rgen")
        .arg("tests/fixtures/ray_tracing_probe.rgen.glsl")
        .arg("-o")
        .arg(&output)
        .arg("--target-env")
        .arg("vulkan1.2")
        .output()
        .unwrap();
    if !status.status.success() {
        return Err(format!(
            "glslangValidator failed for the ray generation shader: {}",
            text(&status.stderr)
        ));
    }
    Ok(())
}

fn output_log(registry: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(registry.join(name).join("output.log")).ok()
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

fn launch(registry: &Path, name: &str, shaders: &Path) -> Result<Target, String> {
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_ray_tracing_probe"));
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "vulkan", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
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
    reason.contains("glslangValidator")
        || reason.contains("ray tracing unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("not running")
        || reason.contains("LAMPAS_PROBE_SHADER_DIR")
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
fn ray_tracing_pipeline_trace_instrumentation_messages_hardware() {
    let directory = TempDir::new("debug");
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&shaders).unwrap();
    if let Err(reason) = compile_raygen(&shaders) {
        if skip(&reason) {
            eprintln!("skipping Vulkan ray tracing hardware test: {reason}");
            return;
        }
        panic!("{reason}");
    }
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match launch(&registry, "ray-tracing", &shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan ray tracing hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("ray tracing probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("ray-tracing.lcap");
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
            eprintln!("skipping Vulkan ray tracing hardware test: {reason}");
            return;
        }
        panic!("ray tracing capture failed: {reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");

    let capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let model = lampas_frame::Frame::build(&capture, frame).unwrap();
    let trace_event = model
        .events
        .iter()
        .find(|event| event.kind == EventKind::Dispatch && event.pipeline.is_some())
        .expect("capture holds the ray tracing dispatch");
    let event_arg = trace_event.id.raw().to_string();
    let frame_arg = frame.to_string();

    let replay = run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "ray tracing replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "ray tracing replay is not clean:\n{replay}"
    );
    let trace = run_ok(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "ray-generation",
            "--invocation",
            "0",
            "0",
            "0",
            "--validate",
        ],
        "ray generation trace",
    );
    assert!(
        trace.contains("trace pipeline ")
            && trace.contains("stage ray-generation")
            && trace.contains("=> 40")
            && trace.contains("=> 80")
            && trace.contains("validate active messages=0"),
        "ray generation trace failed:\n{trace}"
    );
    let instrumentation = run_ok(
        &registry,
        &[
            "instrumentation",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--event",
            &event_arg,
            "--stage",
            "ray-generation",
            "--validate",
        ],
        "ray generation instrumentation",
    );
    assert!(
        instrumentation.contains(&format!(
            "instrumentation frame {frame} event {trace_event_id} stage ray-generation pipeline ",
            trace_event_id = trace_event.id.raw()
        )) && instrumentation.contains("blocks 1")
            && instrumentation.contains("validate active messages=0"),
        "ray generation instrumentation failed:\n{instrumentation}"
    );
    let messages = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--validate",
        ],
        "ray generation messages",
    );
    assert!(
        messages.contains(&format!("messages event={event_arg} pipeline="))
            && messages.contains("stage=ray generation")
            && messages.contains("text=\"raygen value=40 product=80\"")
            && messages.contains("validate active messages=0"),
        "ray generation messages failed:\n{messages}"
    );
}
