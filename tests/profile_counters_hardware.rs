#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-profile-counters-hardware-{name}-{}",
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

fn find_tool(name: &str) -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from(name)];
    if let Some(sdk) = std::env::var_os("VULKAN_SDK") {
        candidates.push(PathBuf::from(sdk).join("Bin").join(name));
    }
    for candidate in candidates {
        let status = Command::new(&candidate)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if status.is_ok_and(|status| status.success()) {
            return Some(candidate);
        }
    }
    None
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn compile_vulkan_shaders(directory: &Path) -> Result<(), String> {
    let glslang = find_tool("glslangValidator.exe")
        .ok_or_else(|| "glslangValidator is not installed".to_owned())?;
    for (stage, source, output) in [
        ("vert", "state_probe.vert.glsl", "state_vert.spv"),
        ("frag", "state_probe.frag.glsl", "state_frag.spv"),
        ("comp", "access_probe.comp.glsl", "access_comp.spv"),
    ] {
        let result = Command::new(&glslang)
            .arg("-S")
            .arg(stage)
            .arg(fixture(source))
            .arg("-o")
            .arg(directory.join(output))
            .arg("--target-env")
            .arg("vulkan1.3")
            .output()
            .map_err(|error| format!("glslangValidator launch failed: {error}"))?;
        if !result.status.success() {
            return Err(format!(
                "glslangValidator failed for {source}: {}",
                text(&result.stderr)
            ));
        }
    }
    Ok(())
}

fn compile_direct3d12_shaders(directory: &Path) -> Result<(), String> {
    let dxc = find_tool("dxc.exe").ok_or_else(|| "dxc is not installed".to_owned())?;
    for (target, entry, output) in [
        ("vs_6_8", "vs_main", "state_vs.cso"),
        ("ps_6_8", "ps_main", "state_ps.cso"),
    ] {
        let result = Command::new(&dxc)
            .arg("-T")
            .arg(target)
            .arg("-E")
            .arg(entry)
            .arg(fixture("d3d_state_probe.hlsl"))
            .arg("-Fo")
            .arg(directory.join(output))
            .output()
            .map_err(|error| format!("dxc launch failed: {error}"))?;
        if !result.status.success() {
            return Err(format!(
                "dxc failed for {target}/{entry}: {}",
                text(&result.stderr)
            ));
        }
    }
    Ok(())
}

fn copy_direct3d11_shaders(directory: &Path) -> Result<(), String> {
    for name in ["d3d11_state_probe_vs.dxbc", "d3d11_state_probe_ps.dxbc"] {
        let source = fixture(name);
        let output = directory.join(name);
        std::fs::copy(&source, &output)
            .map_err(|error| format!("copying {}: {error}", source.display()))?;
    }
    Ok(())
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

fn lampas(registry: &Path, runtime: Option<&Path>, arguments: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lampas"));
    command.args(arguments).env("LAMPAS_TARGET_DIR", registry);
    if let Some(runtime) = runtime {
        command.env("LAMPAS_D3D12_RUNTIME", runtime);
    }
    command.output().unwrap()
}

struct Target {
    registry: PathBuf,
    runtime: Option<PathBuf>,
    name: String,
}

impl Drop for Target {
    fn drop(&mut self) {
        let _ = lampas(
            &self.registry,
            self.runtime.as_deref(),
            &["stop", "--target", &self.name, "--timeout", "5"],
        );
    }
}

fn output_log(registry: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(registry.join(name).join("output.log")).ok()
}

fn launch(
    registry: &Path,
    runtime: Option<&Path>,
    api: &str,
    name: &str,
    probe: &Path,
    shaders: &Path,
) -> Result<Target, String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lampas"));
    command
        .args(["launch", "--name", name, "--apis", api, "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER_DIR", shaders);
    if let Some(runtime) = runtime {
        command
            .env("LAMPAS_D3D12_RUNTIME", runtime)
            .env("LAMPAS_PROBE_D3D12_RUNTIME", runtime);
    }
    let output = command.output().unwrap();
    if !output.status.success() {
        return Err(format!(
            "launch failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        ));
    }
    let target = Target {
        registry: registry.to_path_buf(),
        runtime: runtime.map(Path::to_path_buf),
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
            return Err(format!("target {name} never appeared:\n{log}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("D3D12 runtime 1.621")
        || reason.contains("CreateDeviceFactory")
        || reason.contains("ID3D12DeviceFactory")
        || reason.contains("dxc is not installed")
        || reason.contains("glslangValidator is not installed")
        || reason.contains("not running")
        || reason.contains("LAMPAS_PROBE_SHADER_DIR")
        || reason.contains("device:")
        || reason.contains("reading ")
}

fn run_ok(registry: &Path, runtime: Option<&Path>, arguments: &[&str], label: &str) -> String {
    let output = lampas(registry, runtime, arguments);
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(
        output.status.success(),
        "{label} failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    stdout
}

fn capture(
    registry: &Path,
    runtime: Option<&Path>,
    target: &Target,
    frames: &str,
    path: &Path,
) -> Result<(), String> {
    let path_arg = path.to_string_lossy().into_owned();
    let output = lampas(
        registry,
        runtime,
        &[
            "capture",
            "--target",
            &target.name,
            "--frames",
            frames,
            "--timeout",
            "30",
            "--out",
            &path_arg,
        ],
    );
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "capture failed:\nstdout:{}\nstderr:{}",
        text(&output.stdout),
        text(&output.stderr)
    ))
}

fn verify_profile_counters(
    registry: &Path,
    runtime: Option<&Path>,
    capture_arg: &str,
    counter: &str,
    validate: bool,
) {
    let arguments: Vec<&str> = if validate {
        vec!["profile", capture_arg, "--counters", "--validate"]
    } else {
        vec!["profile", capture_arg, "--counters"]
    };
    let text = run_ok(registry, runtime, &arguments, "profile --counters");
    assert!(
        text.contains("event kind gpu share pass label counters"),
        "profile --counters must render the counters column:\n{text}"
    );
    let needle = format!("{counter}=");
    assert!(
        text.contains(&needle),
        "profile --counters must report {counter}:\n{text}"
    );
    let mut observed = 0u64;
    for line in text.lines() {
        let mut tokens = line.split_whitespace();
        let Some(event) = tokens.next() else {
            continue;
        };
        if event.parse::<u32>().is_err() {
            continue;
        }
        if !matches!(tokens.next(), Some("draw" | "dispatch")) {
            continue;
        }
        if let Some(start) = line.find(&needle) {
            let rest = &line[start + needle.len()..];
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let value: u64 = digits
                .parse()
                .unwrap_or_else(|_| panic!("invalid counter {counter} in line: {line}"));
            observed = observed.max(value);
        }
    }
    assert!(
        observed > 0,
        "profile report has no nonzero {counter} on a draw or dispatch:\n{text}"
    );
    let baseline = run_ok(
        registry,
        runtime,
        &["profile", capture_arg],
        "profile without counters",
    );
    assert!(
        !baseline.contains("label counters"),
        "profile without --counters must stay unchanged:\n{baseline}"
    );
}

fn run_capture_probe(
    registry: &Path,
    runtime: Option<&Path>,
    api: &str,
    name: &str,
    probe: &Path,
    shaders: &Path,
    frames: &str,
    capture_path: &Path,
) -> Result<(), String> {
    let target = match launch(registry, runtime, api, name, probe, shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => return Err(reason),
        Err(reason) => return Err(format!("probe launch failed: {reason}")),
    };
    capture(registry, runtime, &target, frames, capture_path)?;
    drop(target);
    Ok(())
}

#[test]
fn vulkan_profile_pipeline_counters_hardware() {
    let directory = TempDir::new("vulkan");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    if let Err(reason) = compile_vulkan_shaders(directory.path()) {
        eprintln!("skipping Vulkan profile counters hardware test: {reason}");
        return;
    }
    let state_capture = directory.path().join("state.lcap");
    let state = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_state_probe"));
    if let Err(reason) = run_capture_probe(
        &registry,
        None,
        "vulkan",
        "profile-vk-state",
        &state,
        directory.path(),
        "2",
        &state_capture,
    ) {
        if skip(&reason) {
            eprintln!("skipping Vulkan profile counters hardware test: {reason}");
            return;
        }
        panic!("Vulkan state capture failed: {reason}");
    }
    run_ok(
        &registry,
        None,
        &["validate", &state_capture.to_string_lossy()],
        "Vulkan state capture validation",
    );
    verify_profile_counters(
        &registry,
        None,
        &state_capture.to_string_lossy(),
        "fragment shader invocations",
        true,
    );
    let access_capture = directory.path().join("access.lcap");
    let access = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_access_probe"));
    if let Err(reason) = run_capture_probe(
        &registry,
        None,
        "vulkan",
        "profile-vk-access",
        &access,
        directory.path(),
        "1",
        &access_capture,
    ) {
        if skip(&reason) {
            eprintln!("skipping Vulkan access profile counters: {reason}");
            return;
        }
        panic!("Vulkan access capture failed: {reason}");
    }
    verify_profile_counters(
        &registry,
        None,
        &access_capture.to_string_lossy(),
        "compute shader invocations",
        false,
    );
}

#[test]
fn direct3d12_profile_pipeline_counters_hardware() {
    let Some(runtime) = runtime_path() else {
        eprintln!("skipping Direct3D 12 profile counters hardware test: runtime not configured");
        return;
    };
    let directory = TempDir::new("direct3d12");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    if let Err(reason) = compile_direct3d12_shaders(directory.path()) {
        eprintln!("skipping Direct3D 12 profile counters hardware test: {reason}");
        return;
    }
    let state_capture = directory.path().join("state.lcap");
    let state = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_state_probe"));
    if let Err(reason) = run_capture_probe(
        &registry,
        Some(&runtime),
        "direct3d",
        "profile-d3d12-state",
        &state,
        directory.path(),
        "2",
        &state_capture,
    ) {
        if skip(&reason) {
            eprintln!("skipping Direct3D 12 profile counters hardware test: {reason}");
            return;
        }
        panic!("Direct3D 12 state capture failed: {reason}");
    }
    verify_profile_counters(
        &registry,
        Some(&runtime),
        &state_capture.to_string_lossy(),
        "fragment shader invocations",
        true,
    );
    let shaders = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures");
    let access_capture = directory.path().join("access.lcap");
    let access = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_access_probe"));
    if let Err(reason) = run_capture_probe(
        &registry,
        Some(&runtime),
        "direct3d",
        "profile-d3d12-access",
        &access,
        &shaders,
        "1",
        &access_capture,
    ) {
        if skip(&reason) {
            eprintln!("skipping Direct3D 12 access profile counters: {reason}");
            return;
        }
        panic!("Direct3D 12 access capture failed: {reason}");
    }
    verify_profile_counters(
        &registry,
        Some(&runtime),
        &access_capture.to_string_lossy(),
        "compute shader invocations",
        false,
    );
}

#[test]
fn direct3d11_profile_pipeline_counters_hardware() {
    let directory = TempDir::new("direct3d11");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    if let Err(reason) = copy_direct3d11_shaders(directory.path()) {
        eprintln!("skipping Direct3D 11 profile counters hardware test: {reason}");
        return;
    }
    let state_capture = directory.path().join("state.lcap");
    let state = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d11_state_probe"));
    if let Err(reason) = run_capture_probe(
        &registry,
        None,
        "direct3d",
        "profile-d3d11-state",
        &state,
        directory.path(),
        "2",
        &state_capture,
    ) {
        if skip(&reason) {
            eprintln!("skipping Direct3D 11 profile counters hardware test: {reason}");
            return;
        }
        panic!("Direct3D 11 state capture failed: {reason}");
    }
    verify_profile_counters(
        &registry,
        None,
        &state_capture.to_string_lossy(),
        "fragment shader invocations",
        true,
    );
    let shaders = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures");
    let access_capture = directory.path().join("access.lcap");
    let access = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d11_access_probe"));
    if let Err(reason) = run_capture_probe(
        &registry,
        None,
        "direct3d",
        "profile-d3d11-access",
        &access,
        &shaders,
        "1",
        &access_capture,
    ) {
        if skip(&reason) {
            eprintln!("skipping Direct3D 11 access profile counters: {reason}");
            return;
        }
        panic!("Direct3D 11 access capture failed: {reason}");
    }
    verify_profile_counters(
        &registry,
        None,
        &access_capture.to_string_lossy(),
        "compute shader invocations",
        false,
    );
}
