#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_frame::EventKind;
use lampas_model::vulkan::{Object, SHADER_CODE_TYPE_SPIRV};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-shader-object-hardware-{name}-{}",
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
    reason.contains("shader object unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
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
fn shader_object_trace_instrumentation_messages_and_override_hardware() {
    let directory = TempDir::new("debug");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_shader_object_probe"));
    let target = match launch(&registry, "shader-object", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan shader object hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("shader object probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("shader-object.lcap");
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
            eprintln!("skipping Vulkan shader object hardware test: {reason}");
            return;
        }
        panic!("shader object capture failed: {reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");

    let capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let model = lampas_frame::Frame::build(&capture, frame).unwrap();
    let dispatch = model
        .events
        .iter()
        .find(|event| event.kind == EventKind::Dispatch)
        .expect("capture holds the shader object dispatch");
    assert!(
        dispatch.pipeline.is_none(),
        "shader object dispatch must not carry a pipeline"
    );
    let state = dispatch.state.as_ref().expect("dispatch carries state");
    let shader_object = *state
        .shader_objects
        .values()
        .next()
        .expect("dispatch binds a shader object");
    let Some(Object::ShaderObject(object)) = capture
        .objects
        .get(shader_object)
        .map(|entry| &entry.object)
    else {
        panic!("resource {} is not a shader object", shader_object.raw());
    };
    assert_eq!(object.code_type, SHADER_CODE_TYPE_SPIRV);
    let event = dispatch.id.raw().to_string();
    let frame_arg = frame.to_string();
    let shader_arg = shader_object.raw().to_string();

    let replay = run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "shader object replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "shader object replay is not clean:\n{replay}"
    );

    let trace = run_ok(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event,
            "--frame",
            &frame_arg,
            "--stage",
            "compute",
            "--invocation",
            "0",
            "0",
            "0",
            "--validate",
        ],
        "shader object trace",
    );
    assert!(
        trace.contains(&format!("trace shaderObject {shader_arg} stage compute"))
            && trace.contains("=> 10")
            && trace.contains("=> 30")
            && trace.contains("=> 3\n")
            && trace.contains("validate active messages=0"),
        "shader object trace did not report its scalar values:\n{trace}"
    );

    let instrumentation = run_ok(
        &registry,
        &[
            "instrumentation",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--event",
            &event,
            "--stage",
            "compute",
            "--validate",
        ],
        "shader object instrumentation",
    );
    assert!(
        instrumentation.contains(&format!(
            "instrumentation frame {frame} event {event} stage compute shaderObject {shader_arg}"
        )) && instrumentation.contains("validate active messages=0"),
        "shader object instrumentation failed:\n{instrumentation}"
    );

    let messages = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event,
            "--frame",
            &frame_arg,
            "--validate",
        ],
        "shader object messages",
    );
    assert!(
        messages.contains(&format!("messages event={event} shaderObject={shader_arg}"))
            && messages.contains("text=\"value=30 f=3.00\"")
            && messages.contains("validate active messages=0"),
        "shader object messages failed:\n{messages}"
    );

    let shader_path = directory.path().join("shader.spv");
    std::fs::write(&shader_path, &object.code).unwrap();
    let override_arg = format!("{shader_arg}={}", shader_path.display());
    let overridden = run_ok(
        &registry,
        &[
            "replay",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--shader",
            &override_arg,
            "--validate",
        ],
        "shader object override",
    );
    assert!(
        overridden.contains(&format!("override shader {shader_arg} words="))
            && overridden.contains("validate active messages=0"),
        "shader object override failed:\n{overridden}"
    );
}
