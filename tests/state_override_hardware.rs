#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-state-override-hardware-{name}-{}",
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

fn dxc() -> Option<PathBuf> {
    find_tool("dxc.exe")
}

fn glslang() -> Option<PathBuf> {
    find_tool("glslangValidator.exe")
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn compile_vulkan_shaders(directory: &Path) -> Result<(), String> {
    let glslang = glslang().ok_or_else(|| "glslangValidator is not installed".to_owned())?;
    for (stage, source, output) in [
        ("vert", "state_probe.vert.glsl", "state_vert.spv"),
        ("frag", "state_probe.frag.glsl", "state_frag.spv"),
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

fn compile_direct3d_shaders(directory: &Path) -> Result<(), String> {
    let dxc = dxc().ok_or_else(|| "dxc is not installed".to_owned())?;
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
    reason.contains("state probe unsupported")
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

fn pixel(bytes: &[u8], x: u32, y: u32) -> [i32; 4] {
    assert_eq!(bytes.len(), (WIDTH * HEIGHT * 4) as usize);
    let index = ((y * WIDTH + x) * 4) as usize;
    [
        bytes[index] as i32,
        bytes[index + 1] as i32,
        bytes[index + 2] as i32,
        bytes[index + 3] as i32,
    ]
}

fn assert_pixel(bytes: &[u8], x: u32, y: u32, expected: [u8; 4], label: &str) {
    let values = pixel(bytes, x, y);
    for (channel, (value, target)) in values.iter().zip(expected.iter()).enumerate() {
        assert!(
            (value - i32::from(*target)).abs() <= 3,
            "{label}: pixel ({x},{y}) channel {channel} is {value}, expected {target} (all {values:?})"
        );
    }
}

const BACKGROUND: [u8; 4] = [26, 51, 77, 255];
const BLUE: [u8; 4] = [51, 77, 230, 255];
const GREEN: [u8; 4] = [51, 230, 77, 255];
const RED: [u8; 4] = [230, 51, 51, 255];
const BLENDED: [u8; 4] = [77, 57, 134, 255];
const UNBLENDED: [u8; 4] = [128, 64, 191, 128];
const WRITE_COLOR: [u8; 4] = [204, 153, 102, 255];
const WRITE_RED: [u8; 4] = [204, 51, 77, 255];
const WRITE_RED_GREEN: [u8; 4] = [204, 153, 77, 255];

fn verify_state_pixels<F>(capture: &Path, directory: &Path, validate: bool, mut run: F)
where
    F: FnMut(&[&str]) -> String,
{
    let capture_arg = capture.to_string_lossy().into_owned();
    let mut replay = |args: &[&str]| -> String {
        let mut all = vec!["replay", capture_arg.as_str()];
        all.extend_from_slice(args);
        if validate {
            all.push("--validate");
        }
        run(&all)
    };
    let baseline_path = directory.join("baseline.raw");
    let baseline_arg = baseline_path.to_string_lossy().into_owned();
    let baseline_text = replay(&["--out", &baseline_arg, "--force"]);
    assert!(
        baseline_text.contains("compare identical"),
        "baseline replay must compare identical:\n{baseline_text}"
    );
    let baseline = std::fs::read(&baseline_path).expect("baseline raw image written");
    assert_pixel(&baseline, 16, 16, BLUE, "baseline depth");
    assert_pixel(&baseline, 48, 16, GREEN, "baseline cull");
    assert_pixel(&baseline, 16, 48, BLENDED, "baseline blend");
    assert_pixel(&baseline, 48, 48, WRITE_COLOR, "baseline write mask");

    let mut check = |name: &str, state: &str, samples: &[(u32, u32, [u8; 4], &str)]| {
        let path = directory.join(format!("{name}.raw"));
        let path_arg = path.to_string_lossy().into_owned();
        let spec = format!("--state={state}");
        let text = replay(&["--out", &path_arg, "--force", &spec]);
        assert!(
            text.contains(&format!("override state {state}")),
            "{name}: replay report omits the override state:\n{text}"
        );
        let bytes = std::fs::read(&path).expect("override raw image written");
        for (x, y, expected, label) in samples {
            assert_pixel(&bytes, *x, *y, *expected, &format!("{name} {label}"));
        }
    };
    check(
        "depth-write-off",
        "depth-write=off",
        &[(16, 16, GREEN, "depth quadrant")],
    );
    check(
        "depth-test-off",
        "depth-test=off",
        &[(16, 16, GREEN, "depth quadrant")],
    );
    check(
        "depth-compare-greater",
        "depth-compare=greater",
        &[(16, 16, BACKGROUND, "depth quadrant")],
    );
    check(
        "cull-front",
        "cull=front",
        &[(48, 16, RED, "cull quadrant")],
    );
    check(
        "cull-none",
        "cull=none",
        &[(48, 16, GREEN, "cull quadrant")],
    );
    check(
        "cull-back",
        "cull=back",
        &[(48, 16, GREEN, "cull quadrant")],
    );
    check(
        "blend-off",
        "blend=off",
        &[(16, 48, UNBLENDED, "blend quadrant")],
    );
    check(
        "blend-on",
        "blend=on",
        &[(16, 48, BLENDED, "blend quadrant")],
    );
    check(
        "write-mask-red",
        "write-mask=r",
        &[(48, 48, WRITE_RED, "write mask quadrant")],
    );
    check(
        "write-mask-rg",
        "write-mask=rg",
        &[(48, 48, WRITE_RED_GREEN, "write mask quadrant")],
    );
    check(
        "write-mask-all",
        "write-mask=rgba",
        &[(48, 48, WRITE_COLOR, "write mask quadrant")],
    );
}

#[test]
fn vulkan_dynamic_state_override_pixels_hardware() {
    let directory = TempDir::new("vulkan");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    if let Err(reason) = compile_vulkan_shaders(directory.path()) {
        eprintln!("skipping Vulkan state override hardware test: {reason}");
        return;
    }
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_state_probe"));
    let target = match launch(
        &registry,
        None,
        "vulkan",
        "state-probe",
        &probe,
        directory.path(),
    ) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan state override hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Vulkan state probe launch failed: {reason}"),
    };
    let capture = directory.path().join("state.lcap");
    let capture_arg = capture.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        None,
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
            eprintln!("skipping Vulkan state override hardware test: {reason}");
            return;
        }
        panic!("Vulkan state capture failed: {reason}");
    }
    drop(target);
    run_ok(
        &registry,
        None,
        &["validate", &capture_arg],
        "capture validation",
    );
    verify_state_pixels(&capture, directory.path(), true, |arguments| {
        run_ok(&registry, None, arguments, "Vulkan replay")
    });
}

#[test]
fn direct3d_state_object_override_pixels_hardware() {
    let Some(runtime) = runtime_path() else {
        eprintln!("skipping Direct3D 12 state override hardware test: runtime not configured");
        return;
    };
    let directory = TempDir::new("direct3d");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    if let Err(reason) = compile_direct3d_shaders(directory.path()) {
        eprintln!("skipping Direct3D 12 state override hardware test: {reason}");
        return;
    }
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_state_probe"));
    let target = match launch(
        &registry,
        Some(&runtime),
        "direct3d",
        "state-probe",
        &probe,
        directory.path(),
    ) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 state override hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 state probe launch failed: {reason}"),
    };
    let capture = directory.path().join("state.lcap");
    let capture_arg = capture.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        Some(&runtime),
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
            eprintln!("skipping Direct3D 12 state override hardware test: {reason}");
            return;
        }
        panic!("Direct3D 12 state capture failed: {reason}");
    }
    drop(target);
    run_ok(
        &registry,
        Some(&runtime),
        &["validate", &capture_arg],
        "capture validation",
    );
    let pipelines = run_ok(
        &registry,
        Some(&runtime),
        &["pipelines", &capture_arg],
        "Direct3D 12 pipeline listing",
    );
    assert!(
        pipelines.lines().any(|line| line.contains(" state-object ")
            && line.contains("programs=1")
            && line.contains("libraries=2")),
        "pipeline listing omits the captured generic program state objects:\n{pipelines}"
    );
    verify_state_pixels(&capture, directory.path(), true, |arguments| {
        run_ok(&registry, Some(&runtime), arguments, "Direct3D 12 replay")
    });
}
