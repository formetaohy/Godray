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
        ("frag", "state_probe_mrt.frag.glsl", "state_frag_mrt.spv"),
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
        ("ps_6_8", "ps_mrt_main", "state_mrt_ps.cso"),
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
    for name in [
        "d3d11_state_probe_vs.dxbc",
        "d3d11_state_probe_ps.dxbc",
        "d3d11_state_probe_mrt_ps.dxbc",
    ] {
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
    launch_scenario(registry, runtime, api, name, probe, shaders, None)
}

fn launch_scenario(
    registry: &Path,
    runtime: Option<&Path>,
    api: &str,
    name: &str,
    probe: &Path,
    shaders: &Path,
    scenario: Option<&str>,
) -> Result<Target, String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lampas"));
    command
        .args(["launch", "--name", name, "--apis", api, "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER_DIR", shaders);
    if let Some(scenario) = scenario {
        command.env("LAMPAS_PROBE_SCENARIO", scenario);
    }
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
    let tolerant_text = replay(&[
        "--image-tolerance",
        "0.001",
        "--relative-tolerance",
        "0.001",
        "--ignore-alpha",
        "--nan-equal",
    ]);
    assert!(
        tolerant_text.contains("compare identical"),
        "tolerant baseline replay must compare identical:\n{tolerant_text}"
    );
    assert!(
        tolerant_text.contains("image #") && tolerant_text.contains("withinTolerance=1"),
        "tolerant baseline replay must report image metrics:\n{tolerant_text}"
    );
    let tolerant_json = replay(&[
        "--image-tolerance",
        "0.001",
        "--relative-tolerance",
        "0.001",
        "--ignore-alpha",
        "--nan-equal",
        "--json",
    ]);
    let parsed: serde_json::Value = serde_json::from_str(&tolerant_json)
        .unwrap_or_else(|error| panic!("invalid tolerant replay json: {error}\n{tolerant_json}"));
    assert_eq!(
        parsed["compare"]["state"], "identical",
        "tolerant replay json state:\n{tolerant_json}"
    );
    let images = parsed["compare"]["images"]
        .as_array()
        .unwrap_or_else(|| panic!("tolerant replay json lacks images:\n{tolerant_json}"));
    assert!(
        !images.is_empty(),
        "tolerant replay json must report image metrics:\n{tolerant_json}"
    );
    for image in images {
        assert_eq!(
            image["within_tolerance"], true,
            "tolerant replay image is outside tolerance:\n{tolerant_json}"
        );
        assert!(
            image["pixels"].as_u64().unwrap_or(0) > 0,
            "tolerant replay image has no pixels:\n{tolerant_json}"
        );
        assert!(
            image["channel_differences"]
                .as_array()
                .is_some_and(|channels| !channels.is_empty()),
            "tolerant replay image lacks channel metrics:\n{tolerant_json}"
        );
    }
    let baseline = std::fs::read(&baseline_path).expect("baseline raw image written");
    assert_pixel(&baseline, 16, 16, BLUE, "baseline depth");
    assert_pixel(&baseline, 48, 16, GREEN, "baseline cull");
    assert_pixel(&baseline, 16, 48, BLENDED, "baseline blend");
    assert_pixel(&baseline, 48, 48, WRITE_COLOR, "baseline write mask");

    let mut check = |name: &str, states: &[&str], samples: &[(u32, u32, [u8; 4], &str)]| {
        let path = directory.join(format!("{name}.raw"));
        let path_arg = path.to_string_lossy().into_owned();
        let specs: Vec<String> = states
            .iter()
            .map(|state| format!("--state={state}"))
            .collect();
        let mut arguments = vec!["--out", path_arg.as_str(), "--force"];
        arguments.extend(specs.iter().map(String::as_str));
        let text = replay(&arguments);
        for state in states {
            let key = state.split_once('=').expect("state spec has a key").0;
            assert!(
                text.contains(&format!("override state {key}=")),
                "{name}: replay report omits override state {key}:\n{text}"
            );
        }
        let bytes = std::fs::read(&path).expect("override raw image written");
        for (x, y, expected, label) in samples {
            assert_pixel(&bytes, *x, *y, *expected, &format!("{name} {label}"));
        }
    };
    check(
        "depth-write-off",
        &["depth-write=off"],
        &[(16, 16, GREEN, "depth quadrant")],
    );
    check(
        "depth-test-off",
        &["depth-test=off"],
        &[(16, 16, GREEN, "depth quadrant")],
    );
    check(
        "depth-compare-greater",
        &["depth-compare=greater"],
        &[(16, 16, BACKGROUND, "depth quadrant")],
    );
    check(
        "cull-front",
        &["cull=front"],
        &[(48, 16, RED, "cull quadrant")],
    );
    check(
        "cull-none",
        &["cull=none"],
        &[(48, 16, GREEN, "cull quadrant")],
    );
    check(
        "cull-back",
        &["cull=back"],
        &[(48, 16, GREEN, "cull quadrant")],
    );
    check(
        "blend-off",
        &["blend=off"],
        &[(16, 48, UNBLENDED, "blend quadrant")],
    );
    check(
        "blend-on",
        &["blend=on"],
        &[(16, 48, BLENDED, "blend quadrant")],
    );
    check(
        "write-mask-red",
        &["write-mask=r"],
        &[(48, 48, WRITE_RED, "write mask quadrant")],
    );
    check(
        "write-mask-rg",
        &["write-mask=rg"],
        &[(48, 48, WRITE_RED_GREEN, "write mask quadrant")],
    );
    check(
        "write-mask-all",
        &["write-mask=rgba"],
        &[(48, 48, WRITE_COLOR, "write mask quadrant")],
    );
    check(
        "viewport-small",
        &["viewport=0,0,16,16"],
        &[
            (8, 8, BLUE, "inside viewport"),
            (24, 24, BACKGROUND, "outside viewport"),
            (48, 16, BACKGROUND, "cull quadrant"),
            (16, 48, BACKGROUND, "blend quadrant"),
            (48, 48, BACKGROUND, "write mask quadrant"),
        ],
    );
    check(
        "scissor-small",
        &["scissor=0,0,16,16"],
        &[
            (8, 8, BLUE, "inside scissor"),
            (24, 24, BACKGROUND, "outside scissor"),
            (48, 16, BACKGROUND, "cull quadrant"),
            (16, 48, BACKGROUND, "blend quadrant"),
            (48, 48, BACKGROUND, "write mask quadrant"),
        ],
    );
    check(
        "front-face-ccw",
        &["front-face=ccw"],
        &[
            (48, 16, RED, "cull quadrant"),
            (16, 16, BLUE, "depth quadrant"),
            (16, 48, BLENDED, "blend quadrant"),
            (48, 48, WRITE_COLOR, "write mask quadrant"),
        ],
    );
    check(
        "fill-mode-wireframe",
        &["fill-mode=wireframe"],
        &[
            (16, 16, BACKGROUND, "depth quadrant"),
            (48, 16, BACKGROUND, "cull quadrant"),
            (16, 48, BACKGROUND, "blend quadrant"),
            (48, 48, BACKGROUND, "write mask quadrant"),
        ],
    );
    check(
        "depth-bias-positive",
        &["depth-bias=1000000000,0,0"],
        &[
            (16, 16, BACKGROUND, "depth quadrant"),
            (48, 16, BACKGROUND, "cull quadrant"),
            (16, 48, BACKGROUND, "blend quadrant"),
            (48, 48, BACKGROUND, "write mask quadrant"),
        ],
    );
    check(
        "blend-one-zero",
        &["blend-src-color=one", "blend-dst-color=zero"],
        &[(16, 48, [128, 64, 191, 255], "blend quadrant")],
    );
    check(
        "blend-op-subtract",
        &["blend-color-op=subtract"],
        &[(16, 48, [51, 6, 57, 255], "blend quadrant")],
    );
    check(
        "blend-constants",
        &[
            "blend-constants=0.5,0.25,0.5,1",
            "blend-src-color=constant-color",
            "blend-dst-color=one-minus-constant-color",
        ],
        &[(16, 48, [77, 54, 134, 255], "blend quadrant")],
    );
    check(
        "blend-alpha-zero",
        &["blend-src-alpha=zero", "blend-dst-alpha=zero"],
        &[(16, 48, [77, 57, 134, 0], "blend quadrant")],
    );
    check(
        "blend-alpha-subtract",
        &["blend-alpha-op=subtract"],
        &[(16, 48, [77, 57, 134, 0], "blend quadrant")],
    );
    check(
        "stencil-equal-fails",
        &[
            "stencil-test=on",
            "stencil-reference=1",
            "stencil-front=keep,replace,keep,equal",
            "stencil-read-mask=0xff",
            "stencil-write-mask=0xff",
        ],
        &[
            (16, 16, BACKGROUND, "depth quadrant"),
            (48, 16, BACKGROUND, "cull quadrant"),
            (16, 48, BACKGROUND, "blend quadrant"),
            (48, 48, BACKGROUND, "write mask quadrant"),
        ],
    );
    check(
        "stencil-read-mask-zero",
        &[
            "stencil-test=on",
            "stencil-reference=1",
            "stencil-front=keep,replace,keep,equal",
            "stencil-read-mask=0",
            "stencil-write-mask=0xff",
        ],
        &[
            (16, 16, BLUE, "depth quadrant"),
            (48, 16, GREEN, "cull quadrant"),
            (16, 48, BLENDED, "blend quadrant"),
            (48, 48, WRITE_COLOR, "write mask quadrant"),
        ],
    );
    check(
        "stencil-back-replace",
        &[
            "cull=none",
            "stencil-test=on",
            "stencil-reference=1",
            "stencil-back=keep,replace,keep,always",
            "stencil-front=keep,keep,keep,not-equal",
            "stencil-write-mask=0xff",
        ],
        &[
            (48, 16, RED, "cull quadrant"),
            (16, 16, BLUE, "depth quadrant"),
            (16, 48, BLENDED, "blend quadrant"),
            (48, 48, WRITE_COLOR, "write mask quadrant"),
        ],
    );
    check(
        "stencil-write-mask-zero",
        &[
            "cull=none",
            "stencil-test=on",
            "stencil-reference=1",
            "stencil-back=keep,replace,keep,always",
            "stencil-front=keep,keep,keep,not-equal",
            "stencil-write-mask=0",
        ],
        &[(48, 16, GREEN, "cull quadrant")],
    );
    check(
        "stencil-write-mask-partial",
        &[
            "cull=none",
            "stencil-test=on",
            "stencil-reference=3",
            "stencil-back=keep,replace,keep,always",
            "stencil-front=keep,keep,keep,equal",
            "stencil-write-mask=0x01",
        ],
        &[(48, 16, RED, "cull quadrant")],
    );
    check(
        "stencil-read-mask-bit",
        &[
            "cull=none",
            "stencil-test=on",
            "stencil-reference=3",
            "stencil-back=keep,replace,keep,always",
            "stencil-front=keep,keep,keep,equal",
            "stencil-write-mask=0x01",
            "stencil-read-mask=0x01",
        ],
        &[(48, 16, GREEN, "cull quadrant")],
    );
    check(
        "sample-mask-zero",
        &["sample-mask=0xfffffffe"],
        &[
            (16, 16, BACKGROUND, "depth quadrant"),
            (48, 16, BACKGROUND, "cull quadrant"),
            (16, 48, BACKGROUND, "blend quadrant"),
            (48, 48, BACKGROUND, "write mask quadrant"),
        ],
    );
}

const A2C_BLENDED: [u8; 4] = [52, 54, 106, 255];
const ONE_SAMPLE_BLENDED: [u8; 4] = [39, 53, 91, 255];
const SLOT_RED_MASK: [u8; 4] = [77, 51, 77, 255];
const SLOT_RED_GREEN_MASK: [u8; 4] = [77, 57, 77, 255];
const SLOT_UNBLENDED_RED_GREEN_MASK: [u8; 4] = [128, 64, 77, 255];
const A2C_RED_MASK: [u8; 4] = [52, 51, 77, 255];

fn verify_msaa_mrt_pixels<F>(capture: &Path, directory: &Path, validate: bool, mut run: F)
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
    let baseline_path = directory.join("msaa-baseline.raw");
    let baseline_arg = baseline_path.to_string_lossy().into_owned();
    let baseline_text = replay(&["--out", &baseline_arg, "--force"]);
    assert!(
        baseline_text.contains("compare identical"),
        "baseline replay must compare identical:\n{baseline_text}"
    );
    let baseline = std::fs::read(&baseline_path).expect("baseline msaa raw image written");
    assert_pixel(&baseline, 16, 32, BLENDED, "baseline msaa slot 0");
    assert_pixel(&baseline, 48, 32, BLENDED, "baseline msaa slot 1");
    let mut check = |name: &str, states: &[&str], left: [u8; 4], right: [u8; 4]| {
        let path = directory.join(format!("msaa-{name}.raw"));
        let path_arg = path.to_string_lossy().into_owned();
        let specs: Vec<String> = states
            .iter()
            .map(|state| format!("--state={state}"))
            .collect();
        let mut arguments = vec!["--out", path_arg.as_str(), "--force"];
        arguments.extend(specs.iter().map(String::as_str));
        let text = replay(&arguments);
        for state in states {
            let key = state.split_once('=').expect("state spec has a key").0;
            assert!(
                text.contains(&format!("override state {key}=")),
                "{name}: replay report omits override state {key}:\n{text}"
            );
        }
        let bytes = std::fs::read(&path).expect("override msaa raw image written");
        assert_pixel(&bytes, 16, 32, left, &format!("{name} slot 0"));
        assert_pixel(&bytes, 48, 32, right, &format!("{name} slot 1"));
    };
    check(
        "alpha-to-coverage",
        &["alpha-to-coverage=on"],
        A2C_BLENDED,
        A2C_BLENDED,
    );
    check(
        "sample-mask-one",
        &["sample-mask=0x1"],
        ONE_SAMPLE_BLENDED,
        ONE_SAMPLE_BLENDED,
    );
    check(
        "sample-mask-zero",
        &["sample-mask=0"],
        BACKGROUND,
        BACKGROUND,
    );
    check(
        "a2c-and-mask",
        &["alpha-to-coverage=on", "sample-mask=0x1"],
        ONE_SAMPLE_BLENDED,
        ONE_SAMPLE_BLENDED,
    );
    check("slot-blend-off", &["blend[1]=off"], BLENDED, UNBLENDED);
    check(
        "slot-write-mask-red",
        &["write-mask[1]=r"],
        BLENDED,
        SLOT_RED_MASK,
    );
    check(
        "slot-write-mask-rg",
        &["write-mask[1]=rg"],
        BLENDED,
        SLOT_RED_GREEN_MASK,
    );
    check(
        "slot-write-mask-none",
        &["write-mask[1]=none"],
        BLENDED,
        BACKGROUND,
    );
    check(
        "slot-blend-off-write-mask-rg",
        &["blend[1]=off", "write-mask[1]=rg"],
        BLENDED,
        SLOT_UNBLENDED_RED_GREEN_MASK,
    );
    check(
        "a2c-write-mask-red",
        &["alpha-to-coverage=on", "write-mask[1]=r"],
        A2C_BLENDED,
        A2C_RED_MASK,
    );
    check(
        "sample-mask-zero-blend-off",
        &["sample-mask=0", "blend[1]=off"],
        BACKGROUND,
        BACKGROUND,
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
    let second = match launch(
        &registry,
        None,
        "vulkan",
        "state-probe-2",
        &probe,
        directory.path(),
    ) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan cross-capture state diff: {reason}");
            return;
        }
        Err(reason) => panic!("Vulkan state probe launch failed: {reason}"),
    };
    let second_capture = directory.path().join("state2.lcap");
    let second_capture_arg = second_capture.to_string_lossy().into_owned();
    let second_output = lampas(
        &registry,
        None,
        &[
            "capture",
            "--target",
            &second.name,
            "--frames",
            "2",
            "--timeout",
            "30",
            "--out",
            &second_capture_arg,
        ],
    );
    drop(second);
    if !second_output.status.success() {
        let reason = format!(
            "capture failed:\nstdout:{}\nstderr:{}",
            text(&second_output.stdout),
            text(&second_output.stderr)
        );
        if skip(&reason) {
            eprintln!("skipping Vulkan cross-capture state diff: {reason}");
            return;
        }
        panic!("Vulkan state capture failed: {reason}");
    }
    let mut identical = false;
    let mut reports = String::new();
    for left_frame in ["1", "2"] {
        for right_frame in ["1", "2"] {
            let diff = run_ok(
                &registry,
                None,
                &[
                    "state-diff",
                    &capture_arg,
                    "6",
                    "6",
                    "--frame",
                    left_frame,
                    "--right-capture",
                    &second_capture_arg,
                    "--right-frame",
                    right_frame,
                ],
                "Vulkan cross-capture state diff",
            );
            if diff.starts_with("state-diff identical=1") {
                identical = true;
            }
            reports.push_str(&diff);
        }
        if identical {
            break;
        }
    }
    assert!(
        identical,
        "cross-capture state diff must normalize capture identity:\n{reports}"
    );
    verify_state_pixels(&capture, directory.path(), true, |arguments| {
        run_ok(&registry, None, arguments, "Vulkan replay")
    });
    let scenario = match launch_scenario(
        &registry,
        None,
        "vulkan",
        "state-probe-msaa",
        &probe,
        directory.path(),
        Some("msaa-mrt"),
    ) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan MSAA scenario: {reason}");
            return;
        }
        Err(reason) => panic!("Vulkan MSAA state probe launch failed: {reason}"),
    };
    let msaa_capture = directory.path().join("state-msaa.lcap");
    let msaa_capture_arg = msaa_capture.to_string_lossy().into_owned();
    let msaa_output = lampas(
        &registry,
        None,
        &[
            "capture",
            "--target",
            &scenario.name,
            "--frames",
            "2",
            "--timeout",
            "30",
            "--out",
            &msaa_capture_arg,
        ],
    );
    let scenario_log = output_log(&registry, &scenario.name).unwrap_or_default();
    drop(scenario);
    if !msaa_output.status.success() {
        let reason = format!(
            "capture failed:\nstdout:{}\nstderr:{}\nlog:{scenario_log}",
            text(&msaa_output.stdout),
            text(&msaa_output.stderr)
        );
        if skip(&reason) {
            eprintln!("skipping Vulkan MSAA scenario: {reason}");
            return;
        }
        panic!("Vulkan MSAA state capture failed: {reason}");
    }
    run_ok(
        &registry,
        None,
        &["validate", &msaa_capture_arg],
        "Vulkan MSAA capture validation",
    );
    verify_msaa_mrt_pixels(&msaa_capture, directory.path(), true, |arguments| {
        run_ok(&registry, None, arguments, "Vulkan MSAA replay")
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
    let scenario = match launch_scenario(
        &registry,
        Some(&runtime),
        "direct3d",
        "state-probe-msaa",
        &probe,
        directory.path(),
        Some("msaa-mrt"),
    ) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 MSAA scenario: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 MSAA state probe launch failed: {reason}"),
    };
    let msaa_capture = directory.path().join("state-msaa.lcap");
    let msaa_capture_arg = msaa_capture.to_string_lossy().into_owned();
    let msaa_output = lampas(
        &registry,
        Some(&runtime),
        &[
            "capture",
            "--target",
            &scenario.name,
            "--frames",
            "2",
            "--timeout",
            "30",
            "--out",
            &msaa_capture_arg,
        ],
    );
    let scenario_log = output_log(&registry, &scenario.name).unwrap_or_default();
    drop(scenario);
    if !msaa_output.status.success() {
        let reason = format!(
            "capture failed:\nstdout:{}\nstderr:{}\nlog:{scenario_log}",
            text(&msaa_output.stdout),
            text(&msaa_output.stderr)
        );
        if skip(&reason) {
            eprintln!("skipping Direct3D 12 MSAA scenario: {reason}");
            return;
        }
        panic!("Direct3D 12 MSAA state capture failed: {reason}");
    }
    run_ok(
        &registry,
        Some(&runtime),
        &["validate", &msaa_capture_arg],
        "Direct3D 12 MSAA capture validation",
    );
    verify_msaa_mrt_pixels(&msaa_capture, directory.path(), true, |arguments| {
        run_ok(
            &registry,
            Some(&runtime),
            arguments,
            "Direct3D 12 MSAA replay",
        )
    });
}

#[test]
fn direct3d11_state_override_pixels_hardware() {
    let directory = TempDir::new("direct3d11");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    if let Err(reason) = copy_direct3d11_shaders(directory.path()) {
        eprintln!("skipping Direct3D 11 state override hardware test: {reason}");
        return;
    }
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d11_state_probe"));
    let target = match launch(
        &registry,
        None,
        "direct3d",
        "state-probe-11",
        &probe,
        directory.path(),
    ) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 11 state override hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 11 state probe launch failed: {reason}"),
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
            eprintln!("skipping Direct3D 11 state override hardware test: {reason}");
            return;
        }
        panic!("Direct3D 11 state capture failed: {reason}");
    }
    drop(target);
    run_ok(
        &registry,
        None,
        &["validate", &capture_arg],
        "capture validation",
    );
    verify_state_pixels(&capture, directory.path(), true, |arguments| {
        run_ok(&registry, None, arguments, "Direct3D 11 replay")
    });
    let scenario = match launch_scenario(
        &registry,
        None,
        "direct3d",
        "state-probe-11-msaa",
        &probe,
        directory.path(),
        Some("msaa-mrt"),
    ) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 11 MSAA scenario: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 11 MSAA state probe launch failed: {reason}"),
    };
    let msaa_capture = directory.path().join("state-msaa.lcap");
    let msaa_capture_arg = msaa_capture.to_string_lossy().into_owned();
    let msaa_output = lampas(
        &registry,
        None,
        &[
            "capture",
            "--target",
            &scenario.name,
            "--frames",
            "2",
            "--timeout",
            "30",
            "--out",
            &msaa_capture_arg,
        ],
    );
    drop(scenario);
    if !msaa_output.status.success() {
        let reason = format!(
            "capture failed:\nstdout:{}\nstderr:{}",
            text(&msaa_output.stdout),
            text(&msaa_output.stderr)
        );
        if skip(&reason) {
            eprintln!("skipping Direct3D 11 MSAA scenario: {reason}");
            return;
        }
        panic!("Direct3D 11 MSAA state capture failed: {reason}");
    }
    run_ok(
        &registry,
        None,
        &["validate", &msaa_capture_arg],
        "Direct3D 11 MSAA capture validation",
    );
    verify_msaa_mrt_pixels(&msaa_capture, directory.path(), true, |arguments| {
        run_ok(&registry, None, arguments, "Direct3D 11 MSAA replay")
    });
}
