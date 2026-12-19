#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use lampas_frame::{DrawCall, EventKind};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-dgc-hardware-{name}-{}",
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

fn compile_shaders(directory: &Path) -> Result<(), String> {
    let Some(glslang) = glslang() else {
        return Err("glslangValidator is not installed".to_owned());
    };
    for (stage, fixture, output) in [
        ("vert", "dgc.vert.glsl", "vert.spv"),
        ("frag", "dgc.frag.glsl", "frag.spv"),
    ] {
        let status = Command::new(&glslang)
            .arg("-S")
            .arg(stage)
            .arg(format!("tests/fixtures/{fixture}"))
            .arg("-o")
            .arg(directory.join(output))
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

fn launch(registry: &Path, name: &str, shaders: &Path, mode: &str) -> Result<Target, String> {
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_dgc_probe"));
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "vulkan", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER_DIR", shaders)
        .env("LAMPAS_PROBE_DGC_MODE", mode)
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
        || reason.contains("dgc unsupported")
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

fn exercise(mode: &str) {
    let directory = TempDir::new(mode);
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&shaders).unwrap();
    if let Err(reason) = compile_shaders(&shaders) {
        if skip(&reason) {
            eprintln!("skipping Vulkan DGC hardware test: {reason}");
            return;
        }
        panic!("{reason}");
    }
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let name = format!("dgc-{mode}");
    let target = match launch(&registry, &name, &shaders, mode) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan DGC hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("DGC probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join(format!("{name}.lcap"));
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
            eprintln!("skipping Vulkan DGC hardware test: {reason}");
            return;
        }
        panic!("DGC capture failed: {reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");
    let capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let model = lampas_frame::Frame::build(&capture, frame).unwrap();
    let event = model
        .events
        .iter()
        .find(|event| {
            event.kind == EventKind::Draw && matches!(event.draw, Some(DrawCall::Generated { .. }))
        })
        .expect("capture holds a generated draw event");
    let event_arg = event.id.raw().to_string();
    let frame_arg = frame.to_string();
    let replay = run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "DGC replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "DGC replay is not clean:\n{replay}"
    );
    let geometry = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--validate",
        ],
        "DGC geometry decode",
    );
    assert!(
        geometry.contains("column location=0 binding=0 format=VK_FORMAT_R32G32B32A32_SFLOAT")
            && geometry.contains("sub=0 of 1 indices elements=3")
            && geometry.contains("-1,-1,0,1")
            && geometry.contains("3,-1,0,1")
            && geometry.contains("-1,3,0,1")
            && geometry.contains("validate active messages=0"),
        "DGC geometry decode failed:\n{geometry}"
    );
    let obj = directory.path().join("dgc.obj");
    let export = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--out",
            &obj.to_string_lossy(),
            "--force",
            "--validate",
        ],
        "DGC vertex export",
    );
    let obj_text = std::fs::read_to_string(&obj).unwrap();
    assert!(
        export.contains("vertices=3 primitives=1")
            && export.contains("validate active messages=0")
            && obj_text.contains("v -1 -1 0")
            && obj_text.contains("v 3 -1 0")
            && obj_text.contains("f 1 2 3"),
        "DGC vertex export failed:\n{export}\n{obj_text}"
    );
}

#[test]
fn vulkan_dgc_capture_replay_and_geometry_export_hardware() {
    for mode in ["ext", "nv"] {
        exercise(mode);
    }
}
