#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_model::direct3d as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-omm-hardware-{name}-{}",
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

fn lampas(registry: &Path, runtime: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(arguments)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_D3D12_RUNTIME", runtime)
        .output()
        .unwrap()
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

fn launch(registry: &Path, runtime: &Path, name: &str, probe: &Path) -> Result<Target, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_D3D12_RUNTIME", runtime)
        .env("LAMPAS_PROBE_D3D12_RUNTIME", runtime)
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
    let deadline = Instant::now() + Duration::from_secs(15);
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
            return Err(format!(
                "target {name} never appeared in the registry:\n{log}"
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("D3D12 runtime 1.621 not configured")
        || reason.contains("CreateDeviceFactory")
        || reason.contains("opacity micromap unsupported")
        || reason.contains("ray tracing unsupported")
        || reason.contains("device:")
        || reason.contains("options5")
        || reason.contains("DXGI")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
        || reason.contains("reading ")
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
fn opacity_micromap_array_capture_replay_query_and_obj_hardware() {
    let Some(runtime) = runtime_path() else {
        eprintln!(
            "skipping Direct3D 12 opacity micromap hardware test: D3D12 runtime 1.621 not configured"
        );
        return;
    };
    let directory = TempDir::new("omm");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_omm_probe"));
    let target = match launch(&registry, &runtime, "d3d-omm", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 opacity micromap hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 opacity micromap probe launch failed: {reason}"),
    };
    let capture = directory.path().join("omm.lcap");
    let capture_arg = capture.to_string_lossy().into_owned();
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
            "20",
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
            eprintln!("skipping Direct3D 12 opacity micromap hardware test: {reason}");
            return;
        }
        panic!("Direct3D 12 opacity micromap capture failed: {reason}");
    }
    drop(target);
    if !capture.is_file() {
        panic!("capture file was not written");
    }
    let data =
        lampas_direct3d::file::Capture::load(&capture, lampas_format::Verification::Complete)
            .expect("capture loads");
    let frame = data
        .frame_indices()
        .into_iter()
        .next()
        .expect("capture holds a frame");
    let commands: Vec<&md::Command> = data
        .frames
        .get(&frame)
        .expect("captured frame exists")
        .commands()
        .collect();
    let array_id = data
        .resources
        .values()
        .find(|resource| resource.name == "probe-omm-array")
        .map(|resource| resource.id)
        .expect("capture holds probe-omm-array");
    let blas_id = data
        .resources
        .values()
        .find(|resource| resource.name == "probe-omm-blas")
        .map(|resource| resource.id)
        .expect("capture holds probe-omm-blas");
    let tlas_id = data
        .resources
        .values()
        .find(|resource| resource.name == "probe-omm-tlas")
        .map(|resource| resource.id)
        .expect("capture holds probe-omm-tlas");
    let index_id = data
        .resources
        .values()
        .find(|resource| resource.name == "probe-omm-index")
        .map(|resource| resource.id)
        .expect("capture holds probe-omm-index");
    let mut omm_event = None;
    let mut blas_event = None;
    let mut tlas_event = None;
    for (index, command) in commands.iter().enumerate() {
        let md::Command::BuildRaytracingAccelerationStructure { build } = command else {
            continue;
        };
        let event = index as u32 + 1;
        match &build.inputs {
            md::AccelerationStructureInputs::OpacityMicromapArray {
                flags,
                histogram,
                input_buffer,
                per_omm_descs,
            } => {
                assert_eq!(*flags, 0);
                assert_eq!(histogram.len(), 1);
                assert_eq!(histogram[0].count, 1);
                assert_eq!(histogram[0].subdivision_level, 1);
                assert_eq!(histogram[0].format, 1);
                assert!(input_buffer.is_some());
                let descs = per_omm_descs.expect("per-OMM descriptor array");
                assert_eq!(descs.stride, 8);
                assert_eq!(build.destination.resource, array_id);
                omm_event = Some(event);
            }
            md::AccelerationStructureInputs::BottomLevel { geometries, .. } => {
                assert_eq!(build.destination.resource, blas_id);
                assert_eq!(geometries.len(), 1);
                let md::AccelerationStructureGeometry::OmmTriangles {
                    flags,
                    triangles,
                    linkage,
                } = &geometries[0]
                else {
                    panic!("BLAS must use OMM triangles: {geometries:?}");
                };
                assert_eq!(*flags, 0);
                assert_eq!(triangles.vertex_format, 6);
                assert_eq!(triangles.vertex_count, 3);
                assert_eq!(triangles.index_count, 0);
                assert_eq!(linkage.index_format, 42);
                assert_eq!(linkage.base_location, 0);
                let index_buffer = linkage.index_buffer.expect("OMM index buffer");
                assert_eq!(index_buffer.stride, 4);
                assert_eq!(index_buffer.address.resource, index_id);
                assert_eq!(
                    linkage.array,
                    Some(md::BufferAddress {
                        resource: array_id,
                        offset: 0,
                    })
                );
                blas_event = Some(event);
            }
            md::AccelerationStructureInputs::TopLevel {
                num_descs,
                instance_descs,
                ..
            } => {
                assert_eq!(build.destination.resource, tlas_id);
                assert_eq!(*num_descs, 1);
                assert!(instance_descs.is_some());
                tlas_event = Some(event);
            }
        }
    }
    let omm_event = omm_event.expect("capture holds the OMM array build");
    let blas_event = blas_event.expect("capture holds the OMM triangle BLAS build");
    let tlas_event = tlas_event.expect("capture holds the TLAS build");
    assert!(
        omm_event < blas_event && blas_event < tlas_event,
        "OMM array, BLAS and TLAS builds must keep dependency order"
    );

    run_ok(
        &registry,
        &runtime,
        &["validate", &capture_arg],
        "capture validation",
    );
    let frame_arg = frame.to_string();
    let replay = run_ok(
        &registry,
        &runtime,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "opacity micromap replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "opacity micromap replay is not clean:\n{replay}"
    );
    let acceleration = run_ok(
        &registry,
        &runtime,
        &["acceleration", &capture_arg, "--frame", &frame_arg],
        "acceleration scene query",
    );
    assert!(
        acceleration.contains(&format!(
            "structure {array_id} offset 0 kind opacity-micromap flags 0 event {omm_event}"
        )),
        "acceleration query lacks the opacity micromap array:\n{acceleration}"
    );
    assert!(
        acceleration.contains(&format!(
            "structure {blas_id} offset 0 kind bottom flags 4 event {blas_event} geometries 1 instances 0 primitives 1"
        )),
        "acceleration query lacks the OMM triangle BLAS:\n{acceleration}"
    );
    assert!(
        acceleration.contains("geometry 0 omm-triangles flags 0 primitives 1")
            && acceleration.contains("format R32G32B32_SFLOAT stride 12"),
        "acceleration query did not decode the OMM triangle geometry:\n{acceleration}"
    );
    assert!(
        acceleration.contains(&format!(
            "geometry 0 omm indices {index_id}@0 index-format U32_UINT base 0 array {array_id}@0"
        )),
        "acceleration query did not decode the OMM linkage:\n{acceleration}"
    );
    assert!(
        acceleration.contains(&format!(
            "structure {tlas_id} offset 0 kind top flags 4 event {tlas_event} geometries 0 instances 1 primitives 0"
        )) && acceleration.contains(&format!("instance 0 blas {blas_id}@0")),
        "acceleration query did not decode the TLAS instance dependency:\n{acceleration}"
    );
    let obj_path = directory.path().join("scene.obj");
    let obj_arg = obj_path.to_string_lossy().into_owned();
    run_ok(
        &registry,
        &runtime,
        &[
            "acceleration",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--out",
            &obj_arg,
            "--force",
        ],
        "acceleration OBJ export",
    );
    let obj = std::fs::read_to_string(&obj_path).expect("acceleration OBJ export exists");
    assert_eq!(
        obj.lines().filter(|line| line.starts_with("v ")).count(),
        3,
        "one instance must export three world-space vertices:\n{obj}"
    );
    assert_eq!(
        obj.lines().filter(|line| line.starts_with("f ")).count(),
        1,
        "one instance must export one triangle:\n{obj}"
    );
    assert!(
        obj.contains("v -0.75 -1 0\n") && obj.contains("v 1.25 -1 0\n"),
        "accelerated triangle positions are missing:\n{obj}"
    );
}
