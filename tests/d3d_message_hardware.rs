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
            "lampas-d3d-message-hardware-{name}-{}-{sequence}",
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

fn fxc() -> Option<PathBuf> {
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

fn compile_shaders(
    directory: &Path,
    fixture: &str,
    shaders: &[(&str, &str, &str)],
) -> Result<(), String> {
    let Some(fxc) = fxc() else {
        return Err("fxc is not installed".to_owned());
    };
    for (target, entry, name) in shaders {
        let output = Command::new(&fxc)
            .args(["/nologo", "/T", target, "/E", entry, "/Fo"])
            .arg(directory.join(name))
            .arg(fixture)
            .output()
            .unwrap();
        if !output.status.success() {
            return Err(format!("fxc failed for {target}: {}", text(&output.stderr)));
        }
    }
    Ok(())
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

fn compile_dxil_shaders(
    directory: &Path,
    fixture: &str,
    shaders: &[(&str, &str, &str)],
) -> Result<(), String> {
    let Some(dxc) = dxc() else {
        return Err("dxc is not installed".to_owned());
    };
    for (target, entry, name) in shaders {
        let output = Command::new(&dxc)
            .args(["-T", target, "-E", entry, "-Fo"])
            .arg(directory.join(name))
            .arg(fixture)
            .output()
            .unwrap();
        if !output.status.success() {
            return Err(format!("dxc failed for {target}: {}", text(&output.stderr)));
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

fn skip_reason(error: &str) -> bool {
    error.contains("fxc is not installed")
        || error.contains("dxc is not installed")
        || error.contains("device:")
        || error.contains("DXGI")
        || error.contains("not running")
}

fn replay_event(registry: &Path, capture: &Path) -> u32 {
    let path = capture.to_string_lossy().into_owned();
    let output = lampas(registry, &["events", &path]);
    let listing = text(&output.stdout);
    for line in listing.lines().rev() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("event ") else {
            continue;
        };
        let Some((id, command)) = rest.split_once(' ') else {
            continue;
        };
        if command.starts_with("draw")
            || command.starts_with("execute-indirect")
            || command.starts_with("dispatch ")
        {
            return id.parse().expect("event id");
        }
    }
    panic!("capture has no replayable event:\n{listing}");
}

fn capture_messages_with(
    name: &str,
    d3d11: bool,
    mode: &str,
    fixture: &str,
    shaders: &[(&str, &str, &str)],
) -> Result<(TempDir, PathBuf, PathBuf, u32), String> {
    let directory = TempDir::new(name);
    let shader_directory = directory.path().join("shaders");
    std::fs::create_dir_all(&shader_directory).unwrap();
    compile_shaders(&shader_directory, fixture, shaders)?;
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target_name = format!("probe-{name}");
    let probe = if d3d11 {
        env!("CARGO_BIN_EXE_lampas_d3d11_geometry_probe")
    } else {
        env!("CARGO_BIN_EXE_lampas_d3d12_geometry_probe")
    };
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", &target_name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", &registry)
        .env("LAMPAS_PROBE_SHADER_DIR", &shader_directory)
        .env("LAMPAS_PROBE_MODE", mode)
        .env("LAMPAS_PROBE_INSTANCES", "1")
        .env("LAMPAS_PROBE_DEBUG_LAYER", "1")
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
        registry: registry.clone(),
        name: target_name.clone(),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let listing = lampas(&registry, &["targets"]);
        if text(&listing.stdout).contains(&target_name) {
            break;
        }
        if Instant::now() >= deadline {
            let log = registry.join(&target_name).join("output.log");
            let detail = std::fs::read_to_string(log).unwrap_or_default();
            return Err(format!("target never appeared\n{detail}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let capture = directory.path().join(format!("{name}.lcap"));
    let capture_arg = capture.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &[
            "capture",
            "--target",
            &target_name,
            "--frames",
            "2",
            "--timeout",
            "20",
            "--out",
            &capture_arg,
        ],
    );
    if !output.status.success() {
        return Err(format!(
            "capture failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        ));
    }
    let event = replay_event(&registry, &capture);
    drop(target);
    Ok((directory, registry, capture, event))
}

fn capture_dxil_messages(
    name: &str,
    mode: &str,
    shaders: &[(&str, &str, &str)],
) -> Result<(TempDir, PathBuf, PathBuf, u32), String> {
    let directory = TempDir::new(name);
    let shader_directory = directory.path().join("shaders");
    std::fs::create_dir_all(&shader_directory).unwrap();
    compile_dxil_shaders(
        &shader_directory,
        "tests/fixtures/d3d_dxil_message_probe.hlsl",
        shaders,
    )?;
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target_name = format!("probe-{name}");
    let probe = env!("CARGO_BIN_EXE_lampas_d3d12_geometry_probe");
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", &target_name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", &registry)
        .env("LAMPAS_PROBE_SHADER_DIR", &shader_directory)
        .env("LAMPAS_PROBE_MODE", mode)
        .env("LAMPAS_PROBE_INSTANCES", "1")
        .env("LAMPAS_PROBE_DEBUG_LAYER", "1")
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
        registry: registry.clone(),
        name: target_name.clone(),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let listing = lampas(&registry, &["targets"]);
        if text(&listing.stdout).contains(&target_name) {
            break;
        }
        if Instant::now() >= deadline {
            let log = registry.join(&target_name).join("output.log");
            let detail = std::fs::read_to_string(log).unwrap_or_default();
            return Err(format!("target never appeared\n{detail}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let capture = directory.path().join(format!("{name}.lcap"));
    let capture_arg = capture.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &[
            "capture",
            "--target",
            &target_name,
            "--frames",
            "2",
            "--timeout",
            "20",
            "--out",
            &capture_arg,
        ],
    );
    if !output.status.success() {
        return Err(format!(
            "capture failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        ));
    }
    let event = replay_event(&registry, &capture);
    drop(target);
    Ok((directory, registry, capture, event))
}

#[test]
fn shader_messages_direct3d12_dxil_compute_hardware() {
    let (directory, registry, capture, event) = match capture_dxil_messages(
        "d3d12-dxil-compute-messages",
        "compute",
        &[("cs_6_0", "cs_main", "cs.cso")],
    ) {
        Ok(result) => result,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 12 DXIL compute message test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 DXIL compute message setup failed: {reason}"),
    };
    let capture_arg = capture.to_string_lossy().into_owned();
    let event_arg = event.to_string();
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--limit",
            "64",
            "--validate",
        ],
    );
    let listing = text(&output.stdout);
    assert!(
        output.status.success(),
        "DXIL compute messages failed ({:?}):\nstdout:{listing}\nstderr:{}",
        output.status.code(),
        text(&output.stderr)
    );
    assert!(
        listing.contains("sites=2 count=16 capacity=64 truncated 0"),
        "{listing}"
    );
    assert!(listing.contains("site=0 stage=compute"), "{listing}");
    assert!(listing.contains("site=1 stage=compute"), "{listing}");
    assert!(listing.contains("text=\"dxil compute 0,0,0\""), "{listing}");
    assert!(listing.contains("text=\"dxil compute 3,0,0\""), "{listing}");
    assert!(listing.contains("text=\"dxil literal %\""), "{listing}");
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--stage",
            "compute",
            "--limit",
            "4",
            "--validate",
        ],
    );
    let truncated = text(&output.stdout);
    assert!(
        output.status.success(),
        "{truncated}\n{}",
        text(&output.stderr)
    );
    assert!(
        truncated.contains("sites=2 count=4 capacity=4 truncated 1"),
        "{truncated}"
    );
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--stage",
            "fragment",
            "--limit",
            "4",
        ],
    );
    assert!(!output.status.success(), "wrong stage accepted");
    let _ = directory;
}

#[test]
fn shader_messages_direct3d12_dxil_pipeline_hardware() {
    let (directory, registry, capture, event) = match capture_dxil_messages(
        "d3d12-dxil-pipeline-messages",
        "vertex",
        &[
            ("vs_6_0", "vs_main", "vs.cso"),
            ("ps_6_0", "ps_main", "ps.cso"),
        ],
    ) {
        Ok(result) => result,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 12 DXIL pipeline message test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 DXIL pipeline message setup failed: {reason}"),
    };
    let capture_arg = capture.to_string_lossy().into_owned();
    let event_arg = event.to_string();
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--stage",
            "vertex",
            "--limit",
            "64",
            "--validate",
        ],
    );
    let vertex = text(&output.stdout);
    assert!(
        output.status.success(),
        "DXIL vertex messages failed:\nstdout:{vertex}\nstderr:{}",
        text(&output.stderr)
    );
    assert!(
        vertex.contains("sites=1 count=6 capacity=64 truncated 0"),
        "{vertex}"
    );
    assert!(vertex.contains("vertex 0 instance 0"), "{vertex}");
    assert!(vertex.contains("dxil vertex 0 0"), "{vertex}");
    assert!(vertex.contains("vertex 5 instance 0"), "{vertex}");
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--stage",
            "fragment",
            "--limit",
            "64",
            "--validate",
        ],
    );
    let fragment = text(&output.stdout);
    assert!(
        output.status.success(),
        "DXIL fragment messages failed:\nstdout:{fragment}\nstderr:{}",
        text(&output.stderr)
    );
    assert!(
        fragment.contains("sites=1 count=64 capacity=64 truncated 1"),
        "{fragment}"
    );
    assert!(fragment.contains("stage=fragment pixel "), "{fragment}");
    assert!(fragment.contains("count=7"), "{fragment}");
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--limit",
            "64",
            "--validate",
        ],
    );
    let combined = text(&output.stdout);
    assert!(
        output.status.success(),
        "DXIL multi-stage messages failed:\nstdout:{combined}\nstderr:{}",
        text(&output.stderr)
    );
    assert!(combined.contains("sites=2"), "{combined}");
    assert!(combined.contains("stage=vertex"), "{combined}");
    assert!(combined.contains("stage=fragment"), "{combined}");
    let _ = directory;
}

fn capture_messages(name: &str, d3d11: bool) -> Result<(TempDir, PathBuf, PathBuf, u32), String> {
    capture_messages_with(
        name,
        d3d11,
        "vertex",
        "tests/fixtures/d3d_message_probe.hlsl",
        &[
            ("vs_5_0", "vs_main", "vs.cso"),
            ("ps_5_0", "ps_main", "ps.cso"),
        ],
    )
}

fn run_messages(name: &str, d3d11: bool) {
    let (directory, registry, capture, event) = match capture_messages(name, d3d11) {
        Ok(result) => result,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping {name} hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("{name} setup failed: {reason}"),
    };
    let capture_arg = capture.to_string_lossy().into_owned();
    let event_arg = event.to_string();
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--limit",
            "64",
            "--validate",
        ],
    );
    let listing = text(&output.stdout);
    assert!(
        output.status.success(),
        "{name} messages failed ({:?}):\nstdout:{listing}\nstderr:{}",
        output.status.code(),
        text(&output.stderr)
    );
    assert!(listing.contains("sites=1"), "{listing}");
    assert!(listing.contains("capacity=64 truncated 1"), "{listing}");
    assert!(listing.contains("stage=fragment"), "{listing}");
    assert!(listing.contains("text=\"pixel "), "{listing}");
    assert!(listing.contains("count=7"), "{listing}");
    assert!(!listing.contains("count=0"), "{listing}");
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--stage",
            "fragment",
            "--limit",
            "4",
        ],
    );
    let listing = text(&output.stdout);
    assert!(output.status.success(), "{listing}");
    assert!(listing.contains("sites=1"), "{listing}");
    assert!(
        listing.contains("count=4 capacity=4 truncated 1"),
        "{listing}"
    );
    assert!(listing.contains("count=7"), "{listing}");
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--stage",
            "vertex",
            "--limit",
            "4",
        ],
    );
    let listing = text(&output.stdout);
    assert!(output.status.success(), "{listing}");
    assert!(listing.contains("sites=0 count=0"), "{listing}");
    let _ = directory;
}

#[test]
fn shader_messages_direct3d11_hardware() {
    run_messages("d3d11-messages", true);
}

#[test]
fn shader_messages_direct3d12_dxbc_hardware() {
    run_messages("d3d12-messages", false);
}

fn run_stage_messages(name: &str, d3d11: bool) {
    let (directory, registry, capture, event) = match capture_messages_with(
        name,
        d3d11,
        "tess_geometry",
        "tests/fixtures/d3d_message_stages.hlsl",
        &[
            ("vs_5_0", "vs_main", "vs.cso"),
            ("ps_5_0", "ps_main", "ps.cso"),
            ("hs_5_0", "hs_main", "hs.cso"),
            ("ds_5_0", "ds_main", "ds.cso"),
            ("gs_5_0", "gs_main", "gs.cso"),
        ],
    ) {
        Ok(result) => result,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping {name} hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("{name} setup failed: {reason}"),
    };
    let capture_arg = capture.to_string_lossy().into_owned();
    let event_arg = event.to_string();
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--limit",
            "256",
            "--validate",
        ],
    );
    let listing = text(&output.stdout);
    assert!(
        output.status.success(),
        "{name} messages failed ({:?}):\nstdout:{listing}\nstderr:{}",
        output.status.code(),
        text(&output.stderr)
    );
    assert!(listing.contains("sites=5"), "{listing}");
    assert!(listing.contains("capacity=256 truncated 1"), "{listing}");
    for expected in [
        "site=0 stage=vertex vertex 0 instance 0 text=\"vertex 0 instance 0 x=-1.00\"",
        "site=1 stage=tessellation evaluation",
        "text=\"domain patch=0 uv=",
        "site=2 stage=geometry primitive",
        "text=\"geometry primitive=",
        "site=3 stage=geometry primitive",
        "text=\"geometry literal % no args\"",
        "site=4 stage=fragment",
        "text=\"pixel x=",
    ] {
        assert!(
            listing.contains(expected),
            "missing {expected:?}:\n{listing}"
        );
    }
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--stage",
            "geometry",
            "--limit",
            "64",
            "--validate",
        ],
    );
    let geometry = text(&output.stdout);
    assert!(
        output.status.success(),
        "{name} geometry messages failed:\nstdout:{geometry}\nstderr:{}",
        text(&output.stderr)
    );
    assert!(geometry.contains("sites=2"), "{geometry}");
    assert!(geometry.contains("site=0 stage=geometry"), "{geometry}");
    assert!(geometry.contains("site=1 stage=geometry"), "{geometry}");
    assert!(
        geometry.contains("text=\"geometry primitive="),
        "{geometry}"
    );
    assert!(
        geometry.contains("text=\"geometry literal % no args\""),
        "{geometry}"
    );
    assert!(!geometry.contains("stage=vertex"), "{geometry}");
    let _ = directory;
}

#[test]
fn shader_messages_stages_direct3d11_hardware() {
    run_stage_messages("d3d11-message-stages", true);
}

#[test]
fn shader_messages_stages_direct3d12_dxbc_hardware() {
    run_stage_messages("d3d12-message-stages", false);
}

fn run_compute_messages(name: &str, d3d11: bool) {
    let (directory, registry, capture, event) = match capture_messages_with(
        name,
        d3d11,
        "compute",
        "tests/fixtures/d3d_message_stages.hlsl",
        &[
            ("vs_5_0", "vs_main", "vs.cso"),
            ("ps_5_0", "ps_main", "ps.cso"),
            ("cs_5_0", "cs_main", "cs.cso"),
        ],
    ) {
        Ok(result) => result,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping {name} hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("{name} setup failed: {reason}"),
    };
    let capture_arg = capture.to_string_lossy().into_owned();
    let event_arg = event.to_string();
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--limit",
            "64",
            "--validate",
        ],
    );
    let listing = text(&output.stdout);
    assert!(
        output.status.success(),
        "{name} messages failed ({:?}):\nstdout:{listing}\nstderr:{}",
        output.status.code(),
        text(&output.stderr)
    );
    assert!(
        listing.contains("sites=2 count=8 capacity=64 truncated 0"),
        "{listing}"
    );
    for expected in [
        "site=0 stage=compute global 0,0,0 text=\"compute 0,0,0\"",
        "site=1 stage=compute global 0,0,0 text=\"compute literal % count=9\"",
        "global 1,0,0 text=\"compute 1,0,0\"",
        "global 3,0,0 text=\"compute 3,0,0\"",
    ] {
        assert!(
            listing.contains(expected),
            "missing {expected:?}:\n{listing}"
        );
    }
    let output = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--stage",
            "compute",
            "--limit",
            "2",
            "--validate",
        ],
    );
    let truncated = text(&output.stdout);
    assert!(
        output.status.success(),
        "{name} compute truncation failed:\nstdout:{truncated}\nstderr:{}",
        text(&output.stderr)
    );
    assert!(
        truncated.contains("sites=2 count=2 capacity=2 truncated 1"),
        "{truncated}"
    );
    let _ = directory;
}

#[test]
fn shader_messages_compute_direct3d11_hardware() {
    run_compute_messages("d3d11-message-compute", true);
}

#[test]
fn shader_messages_compute_direct3d12_dxbc_hardware() {
    run_compute_messages("d3d12-message-compute", false);
}
