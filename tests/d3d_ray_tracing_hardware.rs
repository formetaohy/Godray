#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-ray-tracing-hardware-{name}-{}-{sequence}",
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

fn dxc() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("dxc.exe")];
    if let Some(sdk) = std::env::var_os("VULKAN_SDK") {
        candidates.push(PathBuf::from(sdk).join("Bin").join("dxc.exe"));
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

const FIXTURE: &str = "tests/fixtures/d3d_ray_tracing_probe.hlsl";

fn compile_shaders(directory: &Path) -> Result<(), String> {
    let Some(dxc) = dxc() else {
        return Err("dxc is not installed".to_owned());
    };
    for (name, extra) in [
        ("rt.dxil", None),
        ("rt_override.dxil", Some("-DPROBE_OVERRIDE=1")),
    ] {
        let output = directory.join(name);
        let mut command = Command::new(&dxc);
        command.arg("-T").arg("lib_6_3");
        if let Some(extra) = extra {
            command.arg(extra);
        }
        let result = command
            .arg(FIXTURE)
            .arg("-Fo")
            .arg(&output)
            .output()
            .unwrap();
        if !result.status.success() {
            return Err(format!("dxc failed for {name}: {}", text(&result.stderr)));
        }
    }
    Ok(())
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
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_ray_tracing_probe"));
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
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
        name: name.to_owned(),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let output = lampas(registry, &["targets"]);
        if text(&output.stdout).contains(name) {
            return Ok(target);
        }
        if let Ok(log) = std::fs::read_to_string(registry.join(name).join("output.log"))
            && let Some(line) = log.lines().find(|line| line.contains("probe error:"))
        {
            return Err(line.to_owned());
        }
        if Instant::now() >= deadline {
            let log =
                std::fs::read_to_string(registry.join(name).join("output.log")).unwrap_or_default();
            panic!("target {name} never appeared in the registry:\n{log}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("dxc is not installed")
        || reason.contains("ray tracing unsupported")
        || reason.contains("device:")
        || reason.contains("options5")
        || reason.contains("DXGI")
        || reason.contains("dxgi factory")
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

fn read_words(path: &Path) -> Vec<u32> {
    let bytes = std::fs::read(path).unwrap();
    assert!(bytes.len().is_multiple_of(4), "raw export is word aligned");
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect()
}

struct CaptureSetup {
    directory: TempDir,
    registry: PathBuf,
    capture: PathBuf,
    shaders: PathBuf,
    frame: u32,
    event: u32,
    state_object: lampas_core::ObjectId,
    output: lampas_core::ObjectId,
    data: lampas_direct3d::file::Capture,
}

fn capture_probe() -> Result<CaptureSetup, String> {
    let directory = TempDir::new("raytracing");
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&shaders).unwrap();
    compile_shaders(&shaders)?;
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target_name = "probe-raytracing";
    let target = launch(&registry, target_name, &shaders)?;
    let capture = directory.path().join("raytracing.lcap");
    let capture_arg = capture.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &[
            "capture",
            "--target",
            target_name,
            "--frames",
            "2",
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
        drop(target);
        return Err(reason);
    }
    drop(target);
    if !capture.is_file() {
        return Err("capture file was not written".to_owned());
    }
    let data =
        lampas_direct3d::file::Capture::load(&capture, lampas_format::Verification::Complete)
            .map_err(|error| format!("capture load: {error}"))?;
    let frame = data
        .frame_indices()
        .into_iter()
        .next()
        .ok_or_else(|| "capture holds no frame".to_owned())?;
    let event = data
        .frames
        .get(&frame)
        .ok_or_else(|| format!("capture is missing frame {frame}"))?
        .commands()
        .enumerate()
        .find_map(|(index, command)| {
            matches!(
                command,
                lampas_model::direct3d::Command::DispatchRays { .. }
            )
            .then_some(index as u32 + 1)
        })
        .ok_or_else(|| "capture holds no DispatchRays event".to_owned())?;
    let state_object = data
        .state_objects
        .iter()
        .find_map(|(id, object)| {
            object
                .desc
                .subobjects
                .iter()
                .any(|subobject| {
                    matches!(
                        subobject,
                        lampas_model::direct3d::StateSubobject::DxilLibrary { .. }
                    )
                })
                .then_some(*id)
        })
        .ok_or_else(|| "capture holds no DXIL library state object".to_owned())?;
    let output = data
        .resources
        .values()
        .find(|resource| resource.name == "probe-output")
        .map(|resource| resource.id)
        .ok_or_else(|| "capture holds no probe-output resource".to_owned())?;
    Ok(CaptureSetup {
        directory,
        registry,
        capture,
        shaders,
        frame,
        event,
        state_object,
        output,
        data,
    })
}

#[test]
fn ray_tracing_pipeline_capture_trace_instrumentation_override_hardware() {
    let setup = match capture_probe() {
        Ok(setup) => setup,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 ray tracing hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 ray tracing setup failed: {reason}"),
    };
    let CaptureSetup {
        directory,
        registry,
        capture,
        shaders,
        frame,
        event,
        state_object,
        output,
        data,
    } = setup;
    let capture_arg = capture.to_string_lossy().into_owned();
    let frame_arg = frame.to_string();
    let event_arg = event.to_string();
    let output_arg = output.raw().to_string();
    let state_arg = state_object.raw().to_string();

    run_ok(&registry, &["validate", &capture_arg], "capture validation");

    let frame_model = lampas_query::adapter::direct3d::query_frame(&data, frame);
    let ray_event = frame_model
        .events
        .iter()
        .find(|candidate| candidate.id == event)
        .expect("frame model holds the ray tracing event");
    assert!(
        ray_event
            .accesses
            .iter()
            .any(|access| access.resource == output
                && access.access == lampas_query::Access::ReadWrite),
        "ray tracing event lacks the uav output write access: {:?}",
        ray_event.accesses
    );

    let identifiers: Vec<&str> = data
        .state_object_identifiers
        .keys()
        .filter_map(|(object, kind, name)| {
            (*object == state_object && *kind == lampas_model::direct3d::IdentifierKind::Shader)
                .then_some(name.as_str())
        })
        .collect();
    for expected in [
        "RayGen",
        "MissA",
        "MissB",
        "HitGroup",
        "HitGroupAlt",
        "Callable",
    ] {
        assert!(
            identifiers.contains(&expected),
            "capture identifiers lack {expected}: {identifiers:?}"
        );
    }
    assert_eq!(identifiers.len(), 6, "capture identifiers: {identifiers:?}");

    let replay = run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "ray tracing replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "ray tracing replay is not clean:\n{replay}"
    );

    let draw = run_ok(
        &registry,
        &["draw", &capture_arg, &event_arg, "--frame", &frame_arg],
        "ray tracing draw",
    );
    assert!(
        draw.contains(
            "command dispatch-rays 1x1x1 raygen true miss true hit-group true callable true"
        ) && draw.contains("state-object-raytracing exports=7")
            && draw.contains(&format!("state-object {state_arg}"))
            && draw.contains(&format!("resource={}", output.raw())),
        "ray tracing draw did not describe the state object and bindings:\n{draw}"
    );

    let commands: Vec<&lampas_model::direct3d::Command> = data
        .frames
        .get(&frame)
        .expect("captured frame exists")
        .commands()
        .collect();
    let builds: Vec<(u32, bool)> = commands
        .iter()
        .enumerate()
        .filter_map(|(index, command)| match command {
            lampas_model::direct3d::Command::BuildRaytracingAccelerationStructure { build } => {
                Some((
                    index as u32 + 1,
                    matches!(
                        build.inputs,
                        lampas_model::direct3d::AccelerationStructureInputs::TopLevel { .. }
                    ),
                ))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        builds.len(),
        2,
        "probe must build BLAS and TLAS: {builds:?}"
    );
    let blas = data
        .resources
        .values()
        .find(|resource| resource.name == "probe-blas")
        .map(|resource| resource.id)
        .expect("capture holds probe-blas");
    let tlas = data
        .resources
        .values()
        .find(|resource| resource.name == "probe-tlas")
        .map(|resource| resource.id)
        .expect("capture holds probe-tlas");
    let (blas_event, blas_top) = builds
        .iter()
        .copied()
        .find(|(_, top)| !*top)
        .expect("BLAS build event");
    let (tlas_event, tlas_top) = builds
        .iter()
        .copied()
        .find(|(_, top)| *top)
        .expect("TLAS build event");
    assert!(!blas_top && tlas_top);
    let acceleration = run_ok(
        &registry,
        &["acceleration", &capture_arg, "--frame", &frame_arg],
        "acceleration scene query",
    );
    assert!(
        acceleration.contains("frame ") && acceleration.contains("structures 2"),
        "acceleration query lacks both structures:\n{acceleration}"
    );
    assert!(
        acceleration.contains(&format!(
            "structure {} offset 0 kind bottom flags 4 event {blas_event} geometries 1 instances 0 primitives 1",
            blas.raw()
        )) && acceleration.contains("geometry 0 triangles flags 0 primitives 1")
            && acceleration.contains("format R32G32B32_SFLOAT stride 12")
            && acceleration.contains("indices - index-format -"),
        "acceleration query did not decode build-time BLAS geometry:\n{acceleration}"
    );
    assert!(
        acceleration.contains(&format!(
            "structure {} offset 0 kind top flags 4 event {tlas_event} geometries 0 instances 2 primitives 0",
            tlas.raw()
        )) && acceleration.contains(&format!("instance 0 blas {}@0", blas.raw()))
            && acceleration.contains(&format!("instance 1 blas {}@0", blas.raw()))
            && acceleration.contains("transform 1,0,0,-1.5,0,1,0,0,0,0,1,0")
            && acceleration.contains("transform 1,0,0,1.5,0,1,0,0,0,0,1,0"),
        "acceleration query did not decode build-time TLAS instances:\n{acceleration}"
    );
    let obj_path = directory.path().join("scene.obj");
    let obj_arg = obj_path.to_string_lossy().into_owned();
    run_ok(
        &registry,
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
        6,
        "two instances must export six world-space vertices:\n{obj}"
    );
    assert_eq!(
        obj.lines().filter(|line| line.starts_with("f ")).count(),
        2,
        "two instances must export two triangles:\n{obj}"
    );
    assert!(
        obj.contains("v -2.5 -1 0\n") && obj.contains("v 2.5 -1 0\n"),
        "accelerated triangle positions are missing:\n{obj}"
    );

    let raw_path = directory.path().join("output.raw");
    let raw_arg = raw_path.to_string_lossy().into_owned();
    let replay_output = run_ok(
        &registry,
        &[
            "replay",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--event",
            &event_arg,
            "--image",
            &output_arg,
            "--out",
            &raw_arg,
            "--force",
        ],
        "ray tracing output readback",
    );
    assert!(
        replay_output.contains(&format!("boundary {event}"))
            && replay_output.contains("compare notApplicable boundary")
            && replay_output.contains(&format!("output {}", raw_path.display())),
        "ray tracing readback output is incomplete:\n{replay_output}"
    );
    let words = read_words(&raw_path);
    assert_eq!(&words[..7], &[40, 80, 85, 47, 44, 45, 46]);
    assert_eq!(
        &words[16..23],
        &[16, 17, 18, 19, 20, 21, 22],
        "each ray tracing shader must execute its probe access write"
    );

    let dynamic = lampas_direct3d::windows::dynamic_access(&data, frame, event, true, 1 << 12)
        .expect("ray tracing dynamic access trace");
    assert!(
        dynamic.complete(),
        "ray tracing dynamic access trace is incomplete: {dynamic:?}"
    );
    let write = lampas_shader::access::BindingAccess::from_bools(false, true);
    let output_binding = lampas_shader::access::Binding::new(
        lampas_shader::access::BindingClass::UnorderedAccess,
        0,
        0,
    );
    for expected in [
        lampas_shader::reflect::ShaderStage::RayGeneration,
        lampas_shader::reflect::ShaderStage::Miss,
        lampas_shader::reflect::ShaderStage::ClosestHit,
        lampas_shader::reflect::ShaderStage::AnyHit,
        lampas_shader::reflect::ShaderStage::Callable,
    ] {
        let stage = dynamic.stage(expected).unwrap_or_else(|| {
            panic!("ray tracing dynamic access misses {expected:?}: {dynamic:?}")
        });
        assert!(stage.complete(), "{expected:?} is incomplete: {stage:?}");
        assert!(
            stage
                .binding_access(output_binding, 0)
                .is_some_and(|access| access.write),
            "{expected:?} misses the output write: {stage:?}"
        );
    }
    assert_eq!(
        dynamic
            .stage(lampas_shader::reflect::ShaderStage::Miss)
            .map(|stage| stage.binding_access(output_binding, 0)),
        Some(Some(write)),
        "both miss shaders must merge into one miss stage"
    );
    let usage_dynamic = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &output_arg,
            "--frame",
            &frame_arg,
            "--dynamic",
            "--json",
        ],
        "ray tracing dynamic usage",
    );
    let parsed: serde_json::Value = serde_json::from_str(&usage_dynamic).unwrap();
    let rows = parsed["rows"].as_array().unwrap();
    let ray_row = rows
        .iter()
        .find(|row| row["event"].as_u64() == Some(u64::from(event)))
        .unwrap_or_else(|| panic!("dynamic usage misses the ray tracing event:\n{usage_dynamic}"));
    let elements = ray_row["elements"].as_array().unwrap();
    for expected in [
        "ray generation",
        "miss",
        "closest hit",
        "any hit",
        "callable",
    ] {
        assert!(
            elements.iter().any(|element| {
                element["stage"] == expected
                    && element["set"] == 0
                    && element["binding"] == 0
                    && element["element"] == 0
                    && element["access"] == "write"
            }),
            "dynamic usage misses {expected} for the output resource:\n{usage_dynamic}"
        );
    }

    let override_shader = shaders.join("rt_override.dxil");
    let override_spec = format!(
        "state:{state_arg}:library:0={}",
        override_shader.to_string_lossy()
    );
    let override_path = directory.path().join("override.raw");
    let override_arg = override_path.to_string_lossy().into_owned();
    let override_output = run_ok(
        &registry,
        &[
            "replay",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--event",
            &event_arg,
            "--image",
            &output_arg,
            "--shader",
            &override_spec,
            "--out",
            &override_arg,
            "--force",
        ],
        "ray tracing shader override replay",
    );
    assert!(
        override_output.contains(&format!(
            "override shader state:{state_arg}:library:0 bytes="
        )) && override_output.contains(&format!("boundary {event}"))
            && override_output.contains(&format!("output {}", override_path.display())),
        "ray tracing override replay output is incomplete:\n{override_output}"
    );
    let overridden = read_words(&override_path);
    assert_eq!(&overridden[..7], &[1000, 80, 85, 47, 44, 45, 46]);

    let ambiguous_miss = lampas(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "miss",
            "--invocation",
            "0",
            "0",
            "0",
        ],
    );
    assert!(
        !ambiguous_miss.status.success()
            && text(&ambiguous_miss.stderr).contains("multiple miss shader exports (MissA, MissB)")
            && text(&ambiguous_miss.stderr).contains("--export NAME"),
        "ambiguous miss trace did not require export selection:\nstdout:{}\nstderr:{}",
        text(&ambiguous_miss.stdout),
        text(&ambiguous_miss.stderr)
    );
    let ambiguous_closest = lampas(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "closest-hit",
            "--invocation",
            "0",
            "0",
            "0",
        ],
    );
    assert!(
        !ambiguous_closest.status.success()
            && text(&ambiguous_closest.stderr)
                .contains("multiple closest-hit shader exports (ClosestHit, ClosestHitAlt)")
            && text(&ambiguous_closest.stderr).contains("--export NAME"),
        "ambiguous closest-hit trace did not require export selection:\nstdout:{}\nstderr:{}",
        text(&ambiguous_closest.stdout),
        text(&ambiguous_closest.stderr)
    );

    let trace_cases: [(&str, Option<&str>, &str, &str); 7] = [
        (
            "ray-generation",
            None,
            "stage ray-generation invocation ray-generation launch 0,0,0",
            "=> 40",
        ),
        (
            "miss",
            Some("MissA"),
            "stage miss invocation miss launch 0,0,0",
            "=> 44",
        ),
        (
            "miss",
            Some("MissB"),
            "stage miss invocation miss launch 0,0,0",
            "=> 45",
        ),
        (
            "closest-hit",
            Some("ClosestHit"),
            "stage closest-hit invocation closest-hit launch 0,0,0",
            "=> 85",
        ),
        (
            "closest-hit",
            Some("ClosestHitAlt"),
            "stage closest-hit invocation closest-hit launch 0,0,0",
            "=> 47",
        ),
        (
            "any-hit",
            Some("AnyHit"),
            "stage any-hit invocation any-hit launch 0,0,0",
            "=> 43",
        ),
        (
            "callable",
            None,
            "stage callable invocation callable launch 0,0,0",
            "=> 46",
        ),
    ];
    for (stage, export, header, value) in trace_cases {
        let mut arguments = vec![
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            stage,
            "--invocation",
            "0",
            "0",
            "0",
            "--validate",
        ];
        if let Some(export) = export {
            arguments.push("--export");
            arguments.push(export);
        }
        let trace = run_ok(
            &registry,
            &arguments,
            &format!("{stage} {} trace", export.unwrap_or("default")),
        );
        assert!(
            trace.contains(header) && trace.contains(value),
            "{stage} trace lacks {header:?} or {value:?}:\n{trace}"
        );
    }

    let instrumentation_cases: [(&str, Option<&str>); 5] = [
        ("ray-generation", None),
        ("miss", Some("MissA")),
        ("closest-hit", Some("ClosestHitAlt")),
        ("any-hit", Some("AnyHit")),
        ("callable", None),
    ];
    for (stage, export) in instrumentation_cases {
        let mut arguments = vec![
            "instrumentation",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--event",
            &event_arg,
            "--stage",
            stage,
            "--validate",
        ];
        if let Some(export) = export {
            arguments.push("--export");
            arguments.push(export);
        }
        let instrumentation = run_ok(
            &registry,
            &arguments,
            &format!("{stage} {} instrumentation", export.unwrap_or("default")),
        );
        assert!(
            instrumentation.contains(&format!(
                "instrumentation frame {frame} event {event} stage {stage} pipeline {state_arg}"
            )) && instrumentation.contains("blocks 1 instructions ")
                && instrumentation.contains("count=1"),
            "{stage} instrumentation failed:\n{instrumentation}"
        );
    }

    let missing_export = lampas(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "miss",
            "--export",
            "Nope",
            "--invocation",
            "0",
            "0",
            "0",
        ],
    );
    assert!(
        !missing_export.status.success()
            && text(&missing_export.stderr).contains("has no export \"Nope\""),
        "missing export trace was accepted:\nstdout:{}\nstderr:{}",
        text(&missing_export.stdout),
        text(&missing_export.stderr)
    );
    let wrong_stage = lampas(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "miss",
            "--export",
            "ClosestHit",
            "--invocation",
            "0",
            "0",
            "0",
        ],
    );
    assert!(
        !wrong_stage.status.success()
            && text(&wrong_stage.stderr).contains("is a closest-hit shader, not miss"),
        "wrong stage export trace was accepted:\nstdout:{}\nstderr:{}",
        text(&wrong_stage.stdout),
        text(&wrong_stage.stderr)
    );
    let missing_intersection = lampas(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "intersection",
            "--invocation",
            "0",
            "0",
            "0",
        ],
    );
    assert!(
        !missing_intersection.status.success()
            && text(&missing_intersection.stderr).contains("has no intersection shader export"),
        "missing intersection trace was accepted:\nstdout:{}\nstderr:{}",
        text(&missing_intersection.stdout),
        text(&missing_intersection.stderr)
    );
    let ray_messages = |arguments: &[&str], label: &str| -> String {
        let mut full = vec!["messages", &capture_arg, &event_arg, "--frame", &frame_arg];
        full.extend_from_slice(arguments);
        run_ok(&registry, &full, label)
    };
    let raygen = ray_messages(
        &["--stage", "ray-generation", "--validate"],
        "ray generation messages",
    );
    assert!(
        raygen.contains("sites=1 count=1 capacity=1024 truncated 0")
            && raygen.contains("text=\"raygen value=40 product=80\""),
        "ray generation messages failed:\n{raygen}"
    );
    let miss_a = ray_messages(
        &["--stage", "miss", "--export", "MissA", "--validate"],
        "miss a messages",
    );
    assert!(
        miss_a.contains("sites=1 count=1") && miss_a.contains("text=\"miss a 44\""),
        "miss a messages failed:\n{miss_a}"
    );
    let miss_b = ray_messages(
        &["--stage", "miss", "--export", "MissB", "--validate"],
        "miss b messages",
    );
    assert!(
        miss_b.contains("sites=1 count=1") && miss_b.contains("text=\"miss b 45\""),
        "miss b messages failed:\n{miss_b}"
    );
    let callable = ray_messages(&["--stage", "callable", "--validate"], "callable messages");
    assert!(
        callable.contains("sites=1 count=1") && callable.contains("text=\"callable 46\""),
        "callable messages failed:\n{callable}"
    );
    let any_hit = ray_messages(&["--stage", "any-hit", "--validate"], "any hit messages");
    assert!(
        any_hit.contains("sites=1 count=1") && any_hit.contains("text=\"any hit 43\""),
        "any hit messages failed:\n{any_hit}"
    );
    let hit_group = ray_messages(
        &["--export", "HitGroup", "--validate"],
        "hit group messages",
    );
    assert!(
        hit_group.contains("sites=2 count=2")
            && hit_group.contains("text=\"closest hit 42\"")
            && hit_group.contains("text=\"any hit 43\""),
        "hit group messages failed:\n{hit_group}"
    );
    let hit_group_alt = ray_messages(
        &["--export", "HitGroupAlt", "--validate"],
        "hit group alt messages",
    );
    assert!(
        hit_group_alt.contains("sites=1 count=1")
            && hit_group_alt.contains("text=\"closest hit alt 47\"")
            && !hit_group_alt.contains("closest hit 42"),
        "hit group alt messages failed:\n{hit_group_alt}"
    );
    let hit_group_closest = ray_messages(
        &[
            "--export",
            "HitGroup",
            "--stage",
            "closest-hit",
            "--validate",
        ],
        "hit group closest-hit messages",
    );
    assert!(
        hit_group_closest.contains("sites=1 count=1")
            && hit_group_closest.contains("text=\"closest hit 42\""),
        "hit group closest-hit messages failed:\n{hit_group_closest}"
    );
    let ambiguous_miss = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "miss",
        ],
    );
    assert!(
        !ambiguous_miss.status.success()
            && text(&ambiguous_miss.stderr).contains("multiple miss shader exports (MissA, MissB)")
            && text(&ambiguous_miss.stderr).contains("--export NAME"),
        "ambiguous miss messages did not require export selection:\nstdout:{}\nstderr:{}",
        text(&ambiguous_miss.stdout),
        text(&ambiguous_miss.stderr)
    );
    let ambiguous_closest = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "closest-hit",
        ],
    );
    assert!(
        !ambiguous_closest.status.success()
            && text(&ambiguous_closest.stderr)
                .contains("multiple closest-hit shader exports (ClosestHit, ClosestHitAlt)")
            && text(&ambiguous_closest.stderr).contains("--export NAME"),
        "ambiguous closest-hit messages did not require export selection:\nstdout:{}\nstderr:{}",
        text(&ambiguous_closest.stdout),
        text(&ambiguous_closest.stderr)
    );
    let missing_export = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--export",
            "Nope",
        ],
    );
    assert!(
        !missing_export.status.success()
            && text(&missing_export.stderr).contains("has no export \"Nope\""),
        "missing export messages were accepted:\nstdout:{}\nstderr:{}",
        text(&missing_export.stdout),
        text(&missing_export.stderr)
    );
    let wrong_stage = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "miss",
            "--export",
            "ClosestHit",
        ],
    );
    assert!(
        !wrong_stage.status.success()
            && text(&wrong_stage.stderr).contains("is a closest-hit shader, not miss"),
        "wrong stage export messages were accepted:\nstdout:{}\nstderr:{}",
        text(&wrong_stage.stdout),
        text(&wrong_stage.stderr)
    );
    let missing_stage = lampas(
        &registry,
        &["messages", &capture_arg, &event_arg, "--frame", &frame_arg],
    );
    assert!(
        !missing_stage.status.success()
            && text(&missing_stage.stderr).contains("require --stage or --export"),
        "unqualified ray tracing messages were accepted:\nstdout:{}\nstderr:{}",
        text(&missing_stage.stdout),
        text(&missing_stage.stderr)
    );
}
