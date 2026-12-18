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

fn compile_shaders(directory: &Path) -> Result<(), String> {
    let Some(fxc) = fxc() else {
        return Err("fxc is not installed".to_owned());
    };
    for (target, entry, name) in [
        ("vs_5_0", "vs_main", "vs.cso"),
        ("ps_5_0", "ps_main", "ps.cso"),
    ] {
        let output = Command::new(&fxc)
            .args(["/nologo", "/T", target, "/E", entry, "/Fo"])
            .arg(directory.join(name))
            .arg("tests/fixtures/d3d_message_probe.hlsl")
            .output()
            .unwrap();
        if !output.status.success() {
            return Err(format!("fxc failed: {}", text(&output.stderr)));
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
        || error.contains("device:")
        || error.contains("DXGI")
        || error.contains("not running")
}

fn draw_event(registry: &Path, capture: &Path) -> u32 {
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
        if command.starts_with("draw") || command.starts_with("execute-indirect") {
            return id.parse().expect("event id");
        }
    }
    panic!("capture has no draw event:\n{listing}");
}

fn capture_messages(name: &str, d3d11: bool) -> Result<(TempDir, PathBuf, PathBuf, u32), String> {
    let directory = TempDir::new(name);
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&shaders).unwrap();
    compile_shaders(&shaders)?;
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
        .env("LAMPAS_PROBE_SHADER_DIR", &shaders)
        .env("LAMPAS_PROBE_MODE", "vertex")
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
    let event = draw_event(&registry, &capture);
    drop(target);
    Ok((directory, registry, capture, event))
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
