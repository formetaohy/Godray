#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-linalg-hardware-{name}-{}",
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
        return Some(PathBuf::from(value));
    }
    lampas_environment::configured_path(lampas_environment::Component::D3d12)
        .ok()
        .flatten()
        .filter(|path| path.exists())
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

fn launch(registry: &Path, name: &str, shaders: &Path, runtime: &Path) -> Result<Target, String> {
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_cbuffer_probe"));
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER_DIR", shaders)
        .env("LAMPAS_PROBE_MODE", "linalg")
        .env("LAMPAS_PROBE_D3D12_RUNTIME", runtime)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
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
            return Err(format!(
                "target {name} never appeared:\n{}",
                output_log(registry, name).unwrap_or_default()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("D3D12 runtime")
        || reason.contains("device:")
        || reason.contains("linalg unsupported")
        || reason.contains("compute pipeline:")
        || reason.contains("dxgi factory")
        || reason.contains("unknown cbuffer array mode")
}

#[test]
fn direct3d12_linalg_capture_reflection_hardware() {
    let Some(runtime) = runtime_path() else {
        eprintln!("skipping Direct3D 12 LinAlg hardware test: D3D12 runtime unavailable");
        return;
    };
    let shaders = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("crates")
        .join("lampas-shader")
        .join("tests")
        .join("fixtures");
    let directory = TempDir::new("capture");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match launch(&registry, "linalg-probe", &shaders, &runtime) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 LinAlg hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("LinAlg probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("linalg.lcap");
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
            "capture failed:\nstdout:{}\nstderr:{}\nlog:{}",
            text(&output.stdout),
            text(&output.stderr),
            output_log(&registry, &target.name).unwrap_or_default()
        );
        if skip(&reason) {
            eprintln!("skipping Direct3D 12 LinAlg hardware test: {reason}");
            return;
        }
        panic!("LinAlg capture failed: {reason}");
    }
    drop(target);
    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("LinAlg capture load failed: {error}"));
    assert!(
        !capture.pipelines.is_empty(),
        "LinAlg capture holds no compute pipeline"
    );
    let reflection = lampas_query::adapter::direct3d::reflection::reflection(&capture, &[]);
    let types: Vec<_> = reflection
        .iter()
        .flat_map(|shader| &shader.types)
        .filter(|ty| ty.kind == "linearAlgebraMatrix")
        .collect();
    assert_eq!(types.len(), 3, "{types:?}");
    assert!(types.iter().all(|ty| {
        ty.component == "f32"
            && ty.component_bits == 32
            && !ty.packed
            && ty.rows == Some(16)
            && ty.columns == Some(16)
            && ty.bytes == Some(1024)
            && ty.scope.as_deref() == Some("wave")
    }));
    assert!(types.iter().any(|ty| ty.usage.as_deref() == Some("a")));
    assert!(types.iter().any(|ty| ty.usage.as_deref() == Some("b")));
    assert!(
        types
            .iter()
            .any(|ty| ty.usage.as_deref() == Some("accumulator"))
    );
    let output = lampas(&registry, &["reflection", &capture_arg]);
    let rendered = text(&output.stdout);
    assert!(output.status.success(), "{rendered}");
    assert!(
        rendered.contains("kind=linearAlgebraMatrix component=f32 componentBits=32"),
        "{rendered}"
    );
    let output = lampas(&registry, &["reflection", &capture_arg, "--json"]);
    let rendered = text(&output.stdout);
    assert!(output.status.success(), "{rendered}");
    let json: serde_json::Value = serde_json::from_str(&rendered).unwrap();
    assert!(json["shaders"].as_array().unwrap().iter().any(|shader| {
        shader["types"].as_array().is_some_and(|types| {
            types.iter().any(|ty| {
                ty["kind"] == "linearAlgebraMatrix"
                    && ty["component_bits"] == 32
                    && ty["bytes"] == 1024
            })
        })
    }));
}
