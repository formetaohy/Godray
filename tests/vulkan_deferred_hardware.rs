#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-deferred-hardware-{name}-{}",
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
    candidates.into_iter().find(|candidate| {
        Command::new(candidate)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    })
}

fn compile_shaders(directory: &Path) -> Result<(), String> {
    let Some(glslang) = glslang() else {
        return Err("glslangValidator is not installed".to_owned());
    };
    let shaders = [
        ("rgen", "ray_tracing_probe.rgen.glsl", "raygen.spv"),
        (
            "rgen",
            "ray_tracing_probe.linked.rgen.glsl",
            "linked_raygen.spv",
        ),
        ("rmiss", "ray_tracing_probe.miss_a.glsl", "miss_a.spv"),
        ("rmiss", "ray_tracing_probe.miss_b.glsl", "miss_b.spv"),
        ("rahit", "ray_tracing_probe.ahit.glsl", "ahit.spv"),
        ("rchit", "ray_tracing_probe.chit.glsl", "chit.spv"),
        ("rchit", "ray_tracing_probe.pchit.glsl", "pchit.spv"),
        ("rint", "ray_tracing_probe.isect.glsl", "isect.spv"),
        ("rcall", "ray_tracing_probe.call.glsl", "call.spv"),
    ];
    for (stage, fixture, output_name) in shaders {
        let output = directory.join(output_name);
        let status = Command::new(&glslang)
            .arg("-S")
            .arg(stage)
            .arg(format!("tests/fixtures/{fixture}"))
            .arg("-o")
            .arg(&output)
            .arg("--target-env")
            .arg("vulkan1.2")
            .output()
            .unwrap();
        if !status.status.success() {
            return Err(format!(
                "glslangValidator failed for {fixture}: {}",
                text(&status.stderr)
            ));
        }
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
        .env("LAMPAS_PROBE_DEFERRED", "1")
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
        if text(&output.stdout).contains(name)
            && let Some(log) = output_log(registry, name)
            && (log.contains("probe pipeline deferred") || log.contains("probe ready"))
        {
            return Ok(target);
        }
        if let Some(log) = output_log(registry, name)
            && let Some(line) = log.lines().find(|line| line.contains("probe error:"))
        {
            return Err(line.to_owned());
        }
        if Instant::now() >= deadline {
            let log = output_log(registry, name).unwrap_or_default();
            panic!("target {name} never became ready in the registry:\n{log}");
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

#[test]
fn vulkan_deferred_pipeline_operation_capture_replay_and_report_hardware() {
    let directory = TempDir::new("pipeline");
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&shaders).unwrap();
    if let Err(reason) = compile_shaders(&shaders) {
        if skip(&reason) {
            eprintln!("skipping Vulkan deferred hardware test: {reason}");
            return;
        }
        panic!("{reason}");
    }
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match launch(&registry, "deferred", &shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan deferred hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("deferred probe launch failed: {reason}"),
    };
    let log = output_log(&registry, &target.name).unwrap_or_default();
    if !log.contains("probe pipeline deferred") {
        eprintln!("skipping Vulkan deferred hardware test: driver created pipelines immediately");
        return;
    }
    let capture_path = directory.path().join("deferred.lcap");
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
            eprintln!("skipping Vulkan deferred hardware test: {reason}");
            return;
        }
        panic!("deferred capture failed: {reason}");
    }
    let validation = lampas(&registry, &["validate", &capture_arg]);
    assert!(
        validation.status.success(),
        "deferred capture validation failed:\nstdout:{}\nstderr:{}",
        text(&validation.stdout),
        text(&validation.stderr)
    );
    let events = lampas(&registry, &["events", &capture_arg]);
    let events_text = text(&events.stdout);
    assert!(
        events.status.success(),
        "deferred events failed:\nstdout:{events_text}\nstderr:{}",
        text(&events.stderr)
    );
    for expected in [
        "Create #",
        "Submit deferred create-ray-tracing-pipelines",
        "Join #",
        "Query #",
        "Destroy #",
    ] {
        assert!(
            events_text.contains(expected),
            "events must report {expected}:\n{events_text}"
        );
    }
    let replay = lampas(&registry, &["replay", &capture_arg, "--validate"]);
    let replay_stdout = text(&replay.stdout);
    let replay_stderr = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "deferred replay failed:\nstdout:{replay_stdout}\nstderr:{replay_stderr}"
    );
    assert!(
        replay_stdout.contains("compare identical"),
        "deferred replay must compare identical:\n{replay_stdout}\n{replay_stderr}"
    );
    assert!(
        !replay_stderr.contains("VUID"),
        "deferred replay must be validation clean:\n{replay_stderr}"
    );
}
