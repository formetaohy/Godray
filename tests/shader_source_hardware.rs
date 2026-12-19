#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use lampas_model::direct3d as md;
use lampas_model::vulkan::Object;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-shader-source-hardware-{name}-{}",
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

fn launch(
    registry: &Path,
    api: &str,
    name: &str,
    probe: &Path,
    shader_dir: &Path,
) -> Result<Target, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", api, "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER_DIR", shader_dir)
        .env("LAMPAS_PROBE_INSTANCES", "1")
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
            return Err(format!("target {name} never appeared:\n{log}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("not installed")
        || reason.contains("unsupported")
        || reason.contains("device:")
        || reason.contains("probe error:")
        || reason.contains("dxgi factory")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreate")
        || reason.contains("not running")
        || reason.contains("LAMPAS_PROBE_SHADER_DIR")
        || reason.contains("reading ")
}

fn capture(registry: &Path, target: &Target, directory: &Path) -> Result<PathBuf, String> {
    let path = directory.join("capture.lcap");
    let path_arg = path.to_string_lossy().into_owned();
    let output = lampas(
        registry,
        &[
            "capture",
            "--target",
            &target.name,
            "--frames",
            "2",
            "--timeout",
            "30",
            "--out",
            &path_arg,
        ],
    );
    if !output.status.success() {
        return Err(format!(
            "capture failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        ));
    }
    Ok(path)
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

fn find_fxc() -> Option<PathBuf> {
    let direct = Command::new("fxc.exe")
        .arg("/?")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if direct.is_ok() {
        return Some(PathBuf::from("fxc.exe"));
    }
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => return None,
    };
    for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Ok(root) = std::env::var(variable) else {
            continue;
        };
        let bin = PathBuf::from(root)
            .join("Windows Kits")
            .join("10")
            .join("bin");
        let Ok(entries) = std::fs::read_dir(&bin) else {
            continue;
        };
        let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let parts = name
                    .to_string_lossy()
                    .split('.')
                    .map(str::parse::<u32>)
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                Some((parts, entry.path()))
            })
            .collect();
        versions.sort_by(|left, right| right.0.cmp(&left.0));
        for (_, path) in versions {
            let candidate = path.join(arch).join("fxc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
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

fn contains_red_pixel(bytes: &[u8]) -> bool {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .any(|pixel| pixel[0] >= 250 && pixel[1] <= 5 && pixel[2] <= 5 && pixel[3] >= 250)
}

#[test]
fn vulkan_shader_source_override_compiles_validates_and_replays_hardware() {
    let directory = TempDir::new("vulkan");
    let registry = directory.path().join("registry");
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&registry).unwrap();
    std::fs::create_dir_all(&shaders).unwrap();
    let Some(glslang) = find_tool("glslangValidator.exe") else {
        eprintln!(
            "skipping Vulkan shader source override hardware test: glslangValidator is not installed"
        );
        return;
    };
    for (stage, source, output) in [
        ("vert", "state_probe.vert.glsl", "state_vert.spv"),
        ("frag", "state_probe.frag.glsl", "state_frag.spv"),
    ] {
        let result = Command::new(&glslang)
            .arg("-S")
            .arg(stage)
            .arg(fixture(source))
            .arg("-o")
            .arg(shaders.join(output))
            .arg("--target-env")
            .arg("vulkan1.3")
            .output()
            .unwrap();
        if !result.status.success() {
            eprintln!(
                "skipping Vulkan shader source override hardware test: {}",
                text(&result.stderr)
            );
            return;
        }
    }
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_state_probe"));
    let target = match launch(&registry, "vulkan", "vk-source", &probe, &shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan shader source override hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Vulkan state probe launch failed: {reason}"),
    };
    let capture_path = match capture(&registry, &target, directory.path()) {
        Ok(path) => path,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan shader source override hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Vulkan state capture failed: {reason}"),
    };
    drop(target);
    let capture_path_arg = capture_path.to_string_lossy().into_owned();
    let data = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let fragment_id = data
        .objects
        .iter()
        .find_map(|entry| {
            let Object::Shader(shader) = &entry.object else {
                return None;
            };
            let reflection = lampas_shader::Reflection::parse(&shader.code).ok()?;
            reflection
                .entry_points
                .iter()
                .any(|point| point.stage == lampas_shader::ShaderStage::Fragment)
                .then_some(entry.id.raw())
        })
        .expect("capture holds a fragment shader");

    let override_source = directory.path().join("override.frag.glsl");
    std::fs::write(
        &override_source,
        "#version 450\nlayout(location = 0) in vec4 inColor;\nlayout(location = 0) out vec4 outColor;\nvoid main() { outColor = vec4(1.0, 0.0, 0.0, 1.0); }\n",
    )
    .unwrap();
    let image = directory.path().join("override.raw");
    let image_arg = image.to_string_lossy().into_owned();
    let source_spec = format!("{fragment_id}={}", override_source.display());
    let replay = lampas(
        &registry,
        &[
            "replay",
            &capture_path_arg,
            "--out",
            &image_arg,
            "--force",
            "--shader-source",
            &source_spec,
        ],
    );
    let stdout = text(&replay.stdout);
    let stderr = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "Vulkan source override replay failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains(&format!(
            "override shader {fragment_id} source=glsl entry=main words="
        )),
        "replay report omits compiled shader override:\n{stdout}"
    );
    let pixels = std::fs::read(&image).unwrap();
    assert!(
        contains_red_pixel(&pixels),
        "compiled fragment shader did not change the replayed image"
    );

    let incompatible_source = directory.path().join("incompatible.frag.glsl");
    std::fs::write(
        &incompatible_source,
        "#version 450\nlayout(set = 0, binding = 0, std140) uniform Extra { vec4 value; } extra;\nlayout(location = 0) in vec4 inColor;\nlayout(location = 0) out vec4 outColor;\nvoid main() { outColor = extra.value; }\n",
    )
    .unwrap();
    let incompatible_spec = format!("{fragment_id}={}", incompatible_source.display());
    let rejected = lampas(
        &registry,
        &[
            "replay",
            &capture_path_arg,
            "--shader-source",
            &incompatible_spec,
        ],
    );
    let stderr = text(&rejected.stderr);
    let stdout = text(&rejected.stdout);
    assert!(
        !rejected.status.success(),
        "incompatible binding contract must be rejected:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stderr.contains("unexpected binding"),
        "rejection must explain the binding mismatch:\nstdout:{stdout}\nstderr:{stderr}"
    );
}

#[test]
fn direct3d11_shader_source_override_compiles_validates_and_replays_hardware() {
    let directory = TempDir::new("direct3d11");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let shaders = fixture("d3d11_access_probe.hlsl")
        .parent()
        .expect("fixture directory")
        .to_path_buf();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d11_access_probe"));
    let target = match launch(&registry, "direct3d", "d3d11-source", &probe, &shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 11 shader source override hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 11 access probe launch failed: {reason}"),
    };
    let capture_path = match capture(&registry, &target, directory.path()) {
        Ok(path) => path,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 11 shader source override hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 11 capture failed: {reason}"),
    };
    drop(target);
    let capture_path_arg = capture_path.to_string_lossy().into_owned();
    let data =
        lampas_direct3d::d3d11::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap();
    let (shader_id, stage) = data
        .shaders
        .iter()
        .find_map(|(id, shader)| {
            (shader.stage == lampas_model::direct3d11::ShaderStage::Compute)
                .then_some((id.raw(), "compute"))
        })
        .expect("capture holds a compute shader");
    let source_spec = format!(
        "{shader_id}={}",
        fixture("d3d11_access_probe.hlsl").display()
    );
    let replay = lampas(
        &registry,
        &[
            "replay",
            &capture_path_arg,
            "--validate",
            "--shader-source",
            &source_spec,
        ],
    );
    let stdout = text(&replay.stdout);
    let stderr = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "Direct3D 11 source override replay failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains(&format!(
            "override shader-source {shader_id} language=hlsl stage={stage} entry=main"
        )),
        "replay report omits compiled shader override:\n{stdout}"
    );
    assert!(
        stdout.contains("validation errors 0"),
        "Direct3D 11 source override replay raised validation errors:\n{stdout}"
    );
}

#[test]
fn direct3d12_shader_source_override_compiles_validates_and_replays_hardware() {
    let Some(dxc) = find_tool("dxc.exe") else {
        eprintln!(
            "skipping Direct3D 12 shader source override hardware test: dxc is not installed"
        );
        return;
    };
    let directory = TempDir::new("direct3d12");
    let registry = directory.path().join("registry");
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&registry).unwrap();
    std::fs::create_dir_all(&shaders).unwrap();
    let initial_source = shaders.join("source.hlsl");
    std::fs::write(
        &initial_source,
        "struct VOut { float4 pos : SV_Position; float4 color : COLOR0; };\n\
VOut vs_main(uint vertex : SV_VertexID) {\n\
    uint corner = vertex % 6;\n\
    float2 p = float2(-1.0, -1.0);\n\
    if (corner == 1) { p = float2(-1.0, 1.0); }\n\
    else if (corner == 2) { p = float2(1.0, -1.0); }\n\
    else if (corner == 3) { p = float2(1.0, -1.0); }\n\
    else if (corner == 4) { p = float2(-1.0, 1.0); }\n\
    else if (corner == 5) { p = float2(1.0, 1.0); }\n\
    VOut o; o.pos = float4(p, 0.5, 1.0); o.color = float4(0.2, 0.3, 0.4, 1.0); return o;\n\
}\n\
float4 ps_main(VOut input) : SV_Target { return input.color; }\n",
    )
    .unwrap();
    for (target, entry, output) in [
        ("vs_6_0", "vs_main", "vs.cso"),
        ("ps_6_0", "ps_main", "ps.cso"),
    ] {
        let result = Command::new(&dxc)
            .arg("-T")
            .arg(target)
            .arg("-E")
            .arg(entry)
            .arg(&initial_source)
            .arg("-Fo")
            .arg(shaders.join(output))
            .output()
            .unwrap();
        if !result.status.success() {
            eprintln!(
                "skipping Direct3D 12 shader source override hardware test: dxc failed: {}",
                text(&result.stderr)
            );
            return;
        }
    }
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_geometry_probe"));
    let target = match launch(&registry, "direct3d", "d3d12-source", &probe, &shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 shader source override hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 geometry probe launch failed: {reason}"),
    };
    let capture_path = match capture(&registry, &target, directory.path()) {
        Ok(path) => path,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 shader source override hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 capture failed: {reason}"),
    };
    drop(target);
    let capture_path_arg = capture_path.to_string_lossy().into_owned();
    let data =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap();
    let pipeline_id = data
        .pipelines
        .iter()
        .find_map(|(id, pipeline)| match pipeline {
            md::PipelineDesc::Graphics(graphics) if !graphics.ps.is_empty() => Some(id.raw()),
            _ => None,
        })
        .expect("capture holds a graphics pipeline with a pixel shader");

    let override_source = directory.path().join("override.ps.hlsl");
    std::fs::write(
        &override_source,
        "struct VOut { float4 pos : SV_Position; float4 color : COLOR0; };\nfloat4 ps_main(VOut input) : SV_Target { return float4(1.0, 0.0, 0.0, 1.0); }\n",
    )
    .unwrap();
    let image = directory.path().join("override.raw");
    let image_arg = image.to_string_lossy().into_owned();
    let source_spec = format!("pipeline:{pipeline_id}:ps={}", override_source.display());
    let replay = lampas(
        &registry,
        &[
            "replay",
            &capture_path_arg,
            "--out",
            &image_arg,
            "--force",
            "--shader-source",
            &source_spec,
        ],
    );
    let stdout = text(&replay.stdout);
    let stderr = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "Direct3D 12 source override replay failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains(&format!(
            "override shader-source pipeline:{pipeline_id}:ps language=hlsl stage=fragment entry=ps_main"
        )),
        "replay report omits compiled shader override:\n{stdout}"
    );
    let pixels = std::fs::read(&image).unwrap();
    assert!(
        contains_red_pixel(&pixels),
        "compiled pixel shader did not change the replayed image: report:\n{stdout}"
    );
}

#[test]
fn direct3d12_dxbc_shader_source_override_uses_entry_suffix_hardware() {
    let Some(fxc) = find_fxc() else {
        eprintln!(
            "skipping Direct3D 12 DXBC shader source override hardware test: fxc is not installed"
        );
        return;
    };
    let directory = TempDir::new("direct3d12-dxbc");
    let registry = directory.path().join("registry");
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&registry).unwrap();
    std::fs::create_dir_all(&shaders).unwrap();
    let initial_source = shaders.join("source.hlsl");
    std::fs::write(
        &initial_source,
        "struct VOut { float4 pos : SV_Position; float4 color : COLOR0; };\n\
VOut vs_main(uint vertex : SV_VertexID) {\n\
    uint corner = vertex % 6;\n\
    float2 p = float2(-1.0, -1.0);\n\
    if (corner == 1) { p = float2(-1.0, 1.0); }\n\
    else if (corner == 2) { p = float2(1.0, -1.0); }\n\
    else if (corner == 3) { p = float2(1.0, -1.0); }\n\
    else if (corner == 4) { p = float2(-1.0, 1.0); }\n\
    else if (corner == 5) { p = float2(1.0, 1.0); }\n\
    VOut o; o.pos = float4(p, 0.5, 1.0); o.color = float4(0.2, 0.3, 0.4, 1.0); return o;\n\
}\n\
float4 ps_main(VOut input) : SV_Target { return input.color; }\n",
    )
    .unwrap();
    for (target, entry, output) in [
        ("vs_5_0", "vs_main", "vs.cso"),
        ("ps_5_0", "ps_main", "ps.cso"),
    ] {
        let result = Command::new(&fxc)
            .args(["/nologo", "/T", target, "/E", entry, "/Fo"])
            .arg(shaders.join(output))
            .arg(&initial_source)
            .output()
            .unwrap();
        if !result.status.success() {
            eprintln!(
                "skipping Direct3D 12 DXBC shader source override hardware test: fxc failed: {}",
                text(&result.stderr)
            );
            return;
        }
    }
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_geometry_probe"));
    let target = match launch(&registry, "direct3d", "d3d12-dxbc-source", &probe, &shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 DXBC shader source override hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 DXBC geometry probe launch failed: {reason}"),
    };
    let capture_path = match capture(&registry, &target, directory.path()) {
        Ok(path) => path,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 DXBC shader source override hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 DXBC capture failed: {reason}"),
    };
    drop(target);
    let capture_path_arg = capture_path.to_string_lossy().into_owned();
    let data =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap();
    let pipeline_id = data
        .pipelines
        .iter()
        .find_map(|(id, pipeline)| match pipeline {
            md::PipelineDesc::Graphics(graphics) if !graphics.ps.is_empty() => Some(id.raw()),
            _ => None,
        })
        .expect("capture holds a graphics pipeline with a pixel shader");
    let override_source = directory.path().join("override.ps.hlsl");
    std::fs::write(
        &override_source,
        "struct VOut { float4 pos : SV_Position; float4 color : COLOR0; };\nfloat4 ps_main(VOut input) : SV_Target { return float4(1.0, 0.0, 0.0, 1.0); }\n",
    )
    .unwrap();
    let image = directory.path().join("override.raw");
    let image_arg = image.to_string_lossy().into_owned();
    let source_spec = format!(
        "pipeline:{pipeline_id}:ps@ps_main={}",
        override_source.display()
    );
    let replay = lampas(
        &registry,
        &[
            "replay",
            &capture_path_arg,
            "--out",
            &image_arg,
            "--force",
            "--shader-source",
            &source_spec,
        ],
    );
    let stdout = text(&replay.stdout);
    let stderr = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "Direct3D 12 DXBC source override replay failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains(&format!(
            "override shader-source pipeline:{pipeline_id}:ps language=hlsl stage=fragment entry=ps_main"
        )),
        "replay report omits compiled shader override:\n{stdout}"
    );
    let pixels = std::fs::read(&image).unwrap();
    assert!(
        contains_red_pixel(&pixels),
        "compiled DXBC pixel shader did not change the replayed image:\n{stdout}"
    );
}
