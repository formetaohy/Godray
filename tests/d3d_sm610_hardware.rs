#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_model::direct3d as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-sm610-hardware-{name}-{}",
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
            return Err(format!(
                "target {name} never appeared in the registry:\n{}",
                output_log(registry, name).unwrap_or_default()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("sm610 unsupported")
        || reason.contains("sm610 groupshared unsupported")
        || reason.contains("sm610 compute pipeline unsupported")
        || reason.contains("D3D12 runtime 1.621 not configured")
        || reason.contains("CreateDeviceFactory")
        || reason.contains("device:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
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

#[test]
fn direct3d12_sm610_capture_reflection_and_query_hardware() {
    let Some(runtime) = runtime_path() else {
        eprintln!("skipping Direct3D 12 SM6.10 hardware test: runtime not configured");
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
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_sm610_probe"));
    let target = match launch(&registry, &runtime, &shaders, "sm610-probe", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 SM6.10 hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("SM6.10 probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("sm610.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &runtime,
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
            eprintln!("skipping Direct3D 12 SM6.10 hardware test: {reason}");
            return;
        }
        panic!("SM6.10 capture failed: {reason}");
    }
    drop(target);
    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("SM6.10 capture load failed: {error}"));
    let limits = capture
        .variable_group_shared
        .expect("capture records variable group shared limits");
    assert!(limits.compute >= 65536, "{limits:?}");
    let support = capture
        .raytracing2
        .expect("capture records raytracing2 support");
    assert!(
        !capture.pipelines.is_empty(),
        "capture holds no compute pipeline"
    );
    let frame = *capture.frames.keys().next().expect("capture holds a frame");
    let frame_arg = frame.to_string();

    let summary = run_ok(
        &registry,
        &runtime,
        &["summary", &capture_arg],
        "SM6.10 summary",
    );
    assert!(
        summary.contains(&format!(
            "variableGroupShared cs={} as={} ms={}",
            limits.compute, limits.amplification, limits.mesh
        )),
        "summary omits variable group shared limits:\n{summary}"
    );
    assert!(
        summary.contains(&format!(
            "raytracing2 clusters={} compressedTemplate={}",
            support.clusters_and_ptlas_supported, support.template_instance_prefers_compressed1
        )),
        "summary omits raytracing2 capabilities:\n{summary}"
    );
    let summary_json = run_ok(
        &registry,
        &runtime,
        &["summary", &capture_arg, "--json"],
        "SM6.10 summary json",
    );
    let json: serde_json::Value = serde_json::from_str(&summary_json).unwrap();
    assert_eq!(json["variable_group_shared"]["cs"], limits.compute);
    assert_eq!(json["variable_group_shared"]["as"], limits.amplification);
    assert_eq!(json["variable_group_shared"]["ms"], limits.mesh);
    assert_eq!(
        json["raytracing2"]["clusters_and_ptlas"],
        support.clusters_and_ptlas_supported
    );
    let validate = run_ok(
        &registry,
        &runtime,
        &["validate", &capture_arg],
        "SM6.10 validation",
    );
    assert!(validate.contains("variableGroupShared cs="), "{validate}");
    assert!(validate.contains("raytracing2 clusters="), "{validate}");

    let reflection = run_ok(
        &registry,
        &runtime,
        &["reflection", &capture_arg],
        "SM6.10 compute reflection",
    );
    assert!(reflection.contains("shaderModel pipeline:"), "{reflection}");
    assert!(reflection.contains("version=6.10"), "{reflection}");
    assert!(
        reflection
            .contains("name=main workgroup=64x1x1 groupSharedLimit=65536 groupSharedBytes=65536"),
        "reflection omits group shared metadata:\n{reflection}"
    );
    assert!(reflection.contains("name=groupWaveIndex"), "{reflection}");
    assert!(reflection.contains("name=groupWaveCount"), "{reflection}");
    let reflection_json = run_ok(
        &registry,
        &runtime,
        &["reflection", &capture_arg, "--json"],
        "SM6.10 reflection json",
    );
    let json: serde_json::Value = serde_json::from_str(&reflection_json).unwrap();
    let compute = json["shaders"]
        .as_array()
        .unwrap()
        .iter()
        .find(|shader| shader["stage"] == "compute")
        .expect("compute shader reflection");
    assert_eq!(compute["shader_model"], "6.10");
    assert_eq!(compute["entries"][0]["group_shared_limit"], 65536);
    assert_eq!(compute["entries"][0]["group_shared_bytes"], 65536);
    assert!(
        compute["features"]
            .as_array()
            .unwrap()
            .contains(&serde_json::Value::String("groupWaveIndex".to_owned()))
    );

    if capture.state_objects.is_empty() {
        assert!(
            !support.clusters_and_ptlas_supported,
            "cluster-capable capture omitted its raytracing state object"
        );
        eprintln!("skipping SM6.10 raytracing state object reflection: state object unavailable");
    } else {
        let pipelines = run_ok(
            &registry,
            &runtime,
            &["pipelines", &capture_arg],
            "SM6.10 pipelines",
        );
        assert!(pipelines.contains("state-object "), "{pipelines}");
        if support.clusters_and_ptlas_supported {
            assert!(
                pipelines.contains("raytracingFlagNames=ALLOW_CLUSTERED_GEOMETRY"),
                "state object omits clustered geometry flag names:\n{pipelines}"
            );
            let state_object = capture
                .state_objects
                .values()
                .next()
                .expect("state object captured");
            assert!(state_object.desc.subobjects.iter().any(|subobject| matches!(
                subobject,
                md::StateSubobject::RaytracingPipelineConfig1 { flags, .. }
                    if flags & md::names::RAYTRACING_PIPELINE_FLAG_ALLOW_CLUSTERED_GEOMETRY != 0
            )));
        }
        let library = reflection
            .lines()
            .find(|line| line.contains("state:") && line.contains("library:0"))
            .expect("library reflection shader");
        assert!(library.contains("stage=library"), "{reflection}");
        for feature in [
            "triangleObjectPositions",
            "clusterID",
            "rayQueryCandidateTriangleObjectPositions",
            "rayQueryCommittedTriangleObjectPositions",
            "rayQueryCandidateClusterID",
            "rayQueryCommittedClusterID",
        ] {
            assert!(
                reflection.lines().any(|line| {
                    line.starts_with("feature state:") && line.contains(&format!("name={feature}"))
                }),
                "reflection omits {feature}:\n{reflection}"
            );
        }
    }

    let replay = run_ok(
        &registry,
        &runtime,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "SM6.10 replay",
    );
    assert!(
        replay.contains("validate active messages=0"),
        "SM6.10 replay raised validation errors:\n{replay}"
    );
    assert!(
        !replay.contains("compare differs"),
        "SM6.10 replay differs:\n{replay}"
    );
}
