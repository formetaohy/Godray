#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d11-mapped-hardware-{name}-{}",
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

fn launch(registry: &Path, name: &str, probe: &Path) -> Result<Target, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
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
            panic!("target {name} never appeared in the registry:\n{log}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("unsupported")
        || reason.contains("device:")
        || reason.contains("probe error:")
        || reason.contains("swapchain")
        || reason.contains("not running")
}

#[test]
fn persistent_mapped_buffer_changes_between_frames_replay_identically_hardware() {
    let directory = TempDir::new("persistent");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d11_mapped_probe"));
    let target = match launch(&registry, "mapped-probe", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 11 mapped buffer hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("mapped buffer probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("mapped.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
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
            eprintln!("skipping Direct3D 11 mapped buffer hardware test: {reason}");
            return;
        }
        panic!("mapped buffer capture failed: {reason}");
    }
    drop(target);
    let capture =
        lampas_direct3d::d3d11::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .expect("mapped capture loads");
    let frames: Vec<u32> = capture.frame_indices().into_iter().collect();
    assert!(frames.len() >= 2, "mapped capture holds two frames");
    let (resource_id, _) = capture
        .resources
        .iter()
        .find(|(_, entry)| {
            matches!(
                &entry.resource.kind,
                md::ResourceKind::Buffer(buffer)
                    if buffer.byte_width == 1024 && buffer.usage == 2
            )
        })
        .expect("mapped capture holds the dynamic mapped buffer");
    let contents: Vec<Vec<u8>> = frames
        .iter()
        .filter_map(|frame| capture.content(*frame, *resource_id, ContentStage::Start))
        .map(<[u8]>::to_vec)
        .collect();
    assert!(
        contents.len() >= 2,
        "mapped capture holds start content for both frames"
    );
    assert_ne!(
        contents[0], contents[1],
        "mapped buffer start content must not be reused between frames"
    );
    let validation = lampas(&registry, &["validate", &capture_arg]);
    assert!(
        validation.status.success(),
        "mapped capture validation failed:\nstdout:{}\nstderr:{}",
        text(&validation.stdout),
        text(&validation.stderr)
    );
    let replay = lampas(&registry, &["replay", &capture_arg]);
    let stdout = text(&replay.stdout);
    let stderr = text(&replay.stderr);
    assert!(
        replay.status.success() && stdout.contains("compare identical"),
        "mapped buffer replay must compare identical:\nstdout:{stdout}\nstderr:{stderr}"
    );
    let replay_json = lampas(&registry, &["replay", &capture_arg, "--json"]);
    let stdout = text(&replay_json.stdout);
    let stderr = text(&replay_json.stderr);
    assert!(
        replay_json.status.success(),
        "mapped buffer json replay failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("replay json parses");
    assert_eq!(json["api"], "Direct3D 11");
    assert_eq!(json["compare"]["state"], "identical");
    assert_eq!(json["compare"]["differing_bytes"], 0);
    assert!(
        json["compare"]["resources"].as_u64().unwrap_or(0) > 0,
        "{stdout}"
    );
    assert!(
        json["validation"].is_null() || json["validation"]["errors"] == 0,
        "{stdout}"
    );
}
