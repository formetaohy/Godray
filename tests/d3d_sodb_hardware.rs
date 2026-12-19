#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use lampas_model::direct3d as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-sodb-hardware-{name}-{}",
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

fn compile_shader(
    dxc: &Path,
    fixture: &str,
    target: &str,
    entry: &str,
    output: &Path,
) -> Result<(), String> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(fixture);
    let result = Command::new(dxc)
        .arg("-T")
        .arg(target)
        .arg("-E")
        .arg(entry)
        .arg(source)
        .arg("-Fo")
        .arg(output)
        .output()
        .map_err(|error| format!("dxc launch failed: {error}"))?;
    if !result.status.success() {
        return Err(format!("dxc failed: {}", text(&result.stderr)));
    }
    Ok(())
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
    probe: &Path,
    directory: &Path,
    name: &str,
) -> Result<Target, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_D3D12_RUNTIME", runtime)
        .env("LAMPAS_PROBE_SHADER_DIR", directory)
        .env("LAMPAS_PROBE_DIR", directory)
        .env("LAMPAS_PROBE_FRAMES", "6")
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
            let log = output_log(registry, name).unwrap_or_default();
            return Err(format!(
                "target {name} never appeared in the registry:\n{log}"
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("D3D12 runtime")
        || reason.contains("dxc is not installed")
        || reason.contains("state object database")
        || reason.contains("CreateStateObjectDatabase")
        || reason.contains("device:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
        || reason.contains("probe error:")
}

#[test]
fn state_object_database_capture_report_replay_and_cleanup_hardware() {
    let Some(runtime) = runtime_path() else {
        eprintln!(
            "skipping Direct3D 12 state object database hardware test: runtime not configured"
        );
        return;
    };
    let Some(dxc) = dxc() else {
        eprintln!("skipping Direct3D 12 state object database hardware test: dxc is not installed");
        return;
    };
    let directory = TempDir::new("sodb");
    let run = directory.path().join("run");
    let runtime_directory = run.join("D3D12");
    std::fs::create_dir_all(&runtime_directory).unwrap();
    for (fixture, target, entry, name) in [
        (
            "d3d_readonly_uav_probe.hlsl",
            "cs_6_6",
            "main",
            "sodb_cs.cso",
        ),
        ("d3d_state_probe.hlsl", "vs_6_8", "vs_main", "state_vs.cso"),
        ("d3d_state_probe.hlsl", "ps_6_8", "ps_main", "state_ps.cso"),
    ] {
        if let Err(reason) = compile_shader(&dxc, fixture, target, entry, &run.join(name)) {
            eprintln!("skipping Direct3D 12 state object database hardware test: {reason}");
            return;
        }
    }
    let runtime_dll_name = runtime.file_name().expect("runtime DLL file name");
    std::fs::copy(&runtime, runtime_directory.join(runtime_dll_name)).unwrap();
    if let Some(source_directory) = runtime.parent()
        && let Ok(entries) = std::fs::read_dir(source_directory)
    {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_text = name.to_string_lossy();
            let runtime_name = runtime_dll_name.to_string_lossy();
            if name_text.to_lowercase().ends_with(".dll") && name_text != runtime_name {
                let _ = std::fs::copy(entry.path(), runtime_directory.join(name));
            }
        }
    }
    let probe = run.join("sodb_probe.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_lampas_d3d12_sodb_probe"), &probe).unwrap();

    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match launch(&registry, &runtime, &probe, &run, "sodb") {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 state object database hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("state object database probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("sodb.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &runtime,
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
            eprintln!("skipping Direct3D 12 state object database hardware test: {reason}");
            return;
        }
        panic!("state object database capture failed: {reason}");
    }
    drop(target);

    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("state object database capture load failed: {error}"));
    let sdk_version = capture
        .runtime
        .as_ref()
        .map(|runtime| runtime.sdk_version)
        .unwrap_or(0);
    assert!(
        sdk_version >= 620,
        "state object database capture must use an Agility runtime that exposes SODB, got {sdk_version}"
    );
    assert_eq!(
        capture.state_object_databases.len(),
        1,
        "capture holds exactly one state object database"
    );
    let (&database_id, database) = capture
        .state_object_databases
        .iter()
        .next()
        .expect("state object database exists");
    assert!(
        database.path.ends_with("probe.sodb"),
        "database path {} should point to the probe database",
        database.path
    );
    assert_eq!(database.desc.flags, 0);
    assert_eq!(database.desc.journal_mode, Some(0));
    assert_eq!(database.desc.busy_timeout_ms, Some(5000));
    assert_eq!(database.operations.len(), 13);
    assert!(matches!(
        &database.operations[0],
        md::StateObjectDatabaseOperation::SetApplicationDesc { application }
            if application.executable == "sodb_probe.exe"
                && application.name == "Lampas SODB Probe"
                && application.engine == "Lampas"
                && application.app_id.is_none()
    ));
    let pipeline_subleobjects = |operation: &md::StateObjectDatabaseOperation| match operation {
        md::StateObjectDatabaseOperation::StorePipelineStateDesc {
            key,
            version,
            pipeline,
        } if key == b"compute-pso" && *version == 1 => match pipeline {
            md::PipelineDesc::Stream(stream) => stream.subobjects.len(),
            _ => panic!("compute pipeline state desc must capture as a stream pipeline"),
        },
        other => panic!("expected compute-pso stream store, got {other:?}"),
    };
    assert_eq!(pipeline_subleobjects(&database.operations[1]), 4);
    assert!(matches!(
        database.operations[2],
        md::StateObjectDatabaseOperation::BeginTransaction { kind: 0 }
    ));
    assert!(matches!(
        &database.operations[3],
        md::StateObjectDatabaseOperation::StorePipelineStateDesc { key, .. }
            if key == b"compute-deferred"
    ));
    assert!(matches!(
        database.operations[4],
        md::StateObjectDatabaseOperation::CommitTransaction
    ));
    assert!(matches!(
        database.operations[5],
        md::StateObjectDatabaseOperation::BeginTransaction { kind: 0 }
    ));
    assert!(matches!(
        &database.operations[6],
        md::StateObjectDatabaseOperation::StorePipelineStateDesc { key, .. }
            if key == b"compute-rollback"
    ));
    assert!(matches!(
        database.operations[7],
        md::StateObjectDatabaseOperation::RollbackTransaction
    ));
    assert!(matches!(
        &database.operations[8],
        md::StateObjectDatabaseOperation::StorePipelineStateDesc1 { groups, pipeline }
            if groups.len() == 2
                && groups[0].key == b"gpu-a"
                && groups[0].version == 1
                && groups[1].key == b"gpu-b"
                && groups[1].version == 2
                && matches!(pipeline, md::PipelineDesc::Stream(_))
    ));
    let state_object = match &database.operations[9] {
        md::StateObjectDatabaseOperation::StoreStateObjectDesc {
            key,
            version,
            state_object,
            parent_key,
        } if key == b"generic-state-object" && *version == 1 && parent_key.is_none() => {
            state_object
        }
        other => panic!("expected generic state object store, got {other:?}"),
    };
    assert!(
        state_object
            .subobjects
            .iter()
            .any(|subobject| matches!(subobject, md::StateSubobject::GenericProgram { .. })),
        "captured state object desc must contain its generic program"
    );
    assert!(matches!(
        &database.operations[10],
        md::StateObjectDatabaseOperation::StoreStateObjectDesc1 {
            groups,
            parent_group_key: None,
            created_object: None,
            grow_from_object: None,
            ..
        } if groups.len() == 2
            && groups[0].key == b"so-gpu-a"
            && groups[0].version == 3
            && groups[1].key == b"so-gpu-b"
            && groups[1].version == 4
    ));
    assert!(matches!(
        &database.operations[11],
        md::StateObjectDatabaseOperation::SetApplicationDesc { application }
            if application.app_id == Some([
                0x78, 0x56, 0x34, 0x12, 0xbc, 0x9a, 0xf0, 0xde,
                0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88,
            ])
    ));
    assert!(matches!(
        database.operations[12],
        md::StateObjectDatabaseOperation::Checkpoint {
            mode: 0,
            journal_mode: 0,
            previous_journal_mode: Some(1),
        }
    ));
    let capture_config = capture
        .state_object_database_capture
        .as_ref()
        .expect("capture records state object database capture configuration");
    assert!(capture_config.enabled);
    assert!(
        capture_config
            .path
            .as_deref()
            .is_some_and(|path| path.ends_with("capture.sodb"))
    );

    let databases = lampas(&registry, &runtime, &["databases", &capture_arg]);
    let databases_text = text(&databases.stdout);
    assert!(
        databases.status.success(),
        "databases failed:\nstdout:{databases_text}\nstderr:{}",
        text(&databases.stderr)
    );
    assert!(
        databases_text.contains("databases 1")
            && databases_text.contains("database-capture enabled=1")
            && databases_text.contains("kind=store-pipeline key=compute-pso")
            && databases_text.contains("kind=store-pipeline-groups")
            && databases_text.contains("kind=store-state-object")
            && databases_text.contains("kind=store-state-object-groups")
            && databases_text.contains("kind=commit-transaction")
            && databases_text.contains("kind=rollback-transaction")
            && databases_text.contains("kind=checkpoint"),
        "databases report omits captured operations:\n{databases_text}"
    );
    let databases = lampas(&registry, &runtime, &["databases", &capture_arg, "--json"]);
    assert!(
        databases.status.success(),
        "databases --json failed:\nstdout:{}\nstderr:{}",
        text(&databases.stdout),
        text(&databases.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&databases.stdout).unwrap();
    assert_eq!(json["databases"].as_array().unwrap().len(), 1);
    assert_eq!(
        json["databases"][0]["operations"].as_array().unwrap().len(),
        13
    );
    assert_eq!(json["databases"][0]["id"], database_id.raw());
    assert_eq!(json["capture"]["enabled"], true);

    let validation = lampas(&registry, &runtime, &["validate", &capture_arg]);
    let validation_text = text(&validation.stdout);
    assert!(
        validation.status.success(),
        "validate failed:\nstdout:{validation_text}\nstderr:{}",
        text(&validation.stderr)
    );
    assert!(
        validation_text.contains("stateObjectDatabases 1")
            && validation_text.contains("stateObjectDatabaseOperations 13"),
        "validate report omits state object database counts:\n{validation_text}"
    );

    let replay_temp = directory.path().join("replay-temp");
    std::fs::create_dir_all(&replay_temp).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["replay", &capture_arg, "--validate"])
        .env("LAMPAS_TARGET_DIR", &registry)
        .env("LAMPAS_D3D12_RUNTIME", &runtime)
        .env("TEMP", &replay_temp)
        .env("TMP", &replay_temp)
        .output()
        .unwrap();
    let replay_stdout = text(&output.stdout);
    let replay_stderr = text(&output.stderr);
    assert!(
        output.status.success(),
        "replay failed:\nstdout:{replay_stdout}\nstderr:{replay_stderr}"
    );
    assert!(
        replay_stdout.contains("compare identical")
            && replay_stdout.contains("validation errors 0"),
        "state object database replay is not identical and clean:\n{replay_stdout}"
    );
    let leftovers: Vec<_> = std::fs::read_dir(&replay_temp)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".sodb"))
        .map(|entry| entry.path())
        .collect();
    assert!(
        leftovers.is_empty(),
        "replay left temporary state object databases behind: {leftovers:?}"
    );
}
