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
            "lampas-d3d11-reuse-hardware-{name}-{}",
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
        || reason.contains("dxgi factory")
        || reason.contains("not running")
}

#[test]
fn direct3d11_subresource_fragment_capture_and_replay_hardware() {
    let directory = TempDir::new("fragments");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d11_reuse_probe"));
    let target = match launch(&registry, "d3d11-fragments", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 11 subresource fragment hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("reuse probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("reuse.lcap");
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
            eprintln!("skipping Direct3D 11 subresource fragment hardware test: {reason}");
            return;
        }
        panic!("reuse probe capture failed: {reason}");
    }
    drop(target);
    let capture =
        lampas_direct3d::d3d11::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("reuse capture load failed: {error}"));
    let frames: Vec<u32> = capture.frame_indices().into_iter().take(2).collect();
    assert_eq!(frames.len(), 2, "capture must hold two frames");
    let (resource_id, resource) = capture
        .resources
        .iter()
        .find(|(_, entry)| {
            matches!(
                &entry.resource.kind,
                md::ResourceKind::Texture2D(texture)
                    if texture.width == 16
                        && texture.height == 16
                        && texture.mip_levels == 3
                        && texture.format == 28
            )
        })
        .unwrap_or_else(|| panic!("capture holds no 16x16 mipmapped partial texture"));
    let resource_id = *resource_id;
    let ranges = lampas_direct3d::d3d11::content_ranges(&resource.resource)
        .expect("mipmapped texture has subresource ranges");
    assert_eq!(
        ranges.iter().map(|range| range.len).collect::<Vec<_>>(),
        vec![1024, 256, 64]
    );
    let mut previous_end: Option<Vec<u8>> = None;
    for &frame in &frames {
        let entry = capture.frames.get(&frame).expect("captured frame exists");
        let writes: Vec<&md::Command> = entry
            .commands
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    md::Command::UpdateSubresource {
                        destination,
                        destination_subresource: 0,
                        ..
                    } if *destination == resource_id
                )
            })
            .collect();
        assert_eq!(writes.len(), 1, "frame {frame} subresource update count");
        let md::Command::UpdateSubresource { data, .. } = writes[0] else {
            unreachable!();
        };
        let start = capture
            .content(frame, resource_id, ContentStage::Start)
            .unwrap();
        let end = capture
            .content(frame, resource_id, ContentStage::End)
            .unwrap();
        assert_eq!(start.len(), 1344);
        assert_eq!(end.len(), 1344);
        assert_eq!(&end[..1024], data.as_slice());
        assert_eq!(&end[1024..], &start[1024..]);
        if let Some(previous) = &previous_end {
            assert_eq!(start, previous.as_slice());
        }
        previous_end = Some(end.to_vec());
        if frame == frames[1] {
            assert!(
                capture
                    .content_part_reuses
                    .contains_key(&(frame, resource_id, ContentStage::End)),
                "frame {frame} partial texture end must reuse unchanged subresources"
            );
        }
    }
    let replay = lampas(&registry, &["replay", &capture_arg, "--validate"]);
    let stdout = text(&replay.stdout);
    let stderr = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "reuse replay failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains("compare identical") && stdout.contains("validation errors 0"),
        "reuse replay is not clean:\nstdout:{stdout}\nstderr:{stderr}"
    );
    let replay_json = lampas(&registry, &["replay", &capture_arg, "--validate", "--json"]);
    assert!(
        replay_json.status.success(),
        "reuse json replay failed:\nstdout:{}\nstderr:{}",
        text(&replay_json.stdout),
        text(&replay_json.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&replay_json.stdout)
        .unwrap_or_else(|error| panic!("invalid replay json: {error}"));
    assert_eq!(parsed["api"], "Direct3D 11");
    assert_eq!(parsed["compare"]["state"], "identical");
    assert_eq!(parsed["compare"]["differing_bytes"], 0);
    assert!(parsed["compare"]["resources"].as_u64().unwrap() > 0);
    assert_eq!(
        parsed["compare"]["differences"].as_array().unwrap().len(),
        0
    );
    assert_eq!(parsed["validation"]["errors"], 0);
    let summary = lampas(&registry, &["summary", &capture_arg]);
    let summary_text = text(&summary.stdout);
    assert!(
        summary.status.success()
            && summary_text.contains("contentCapture ")
            && summary_text.contains("contentDedup "),
        "reuse summary lacks content statistics:\n{summary_text}"
    );
}
