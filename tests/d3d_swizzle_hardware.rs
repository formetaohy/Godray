#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_model::ContentStage;
use lampas_model::direct3d as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-swizzle-hardware-{name}-{}",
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
    reason.contains("standard swizzle unsupported")
        || reason.contains("device:")
        || reason.contains("probe error:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
}

#[test]
fn standard_swizzle_cpu_mapping_capture_and_replay_hardware() {
    let directory = TempDir::new("map");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_swizzle_probe"));
    let target = match launch(&registry, "swizzle-map", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 standard swizzle hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("swizzle probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("swizzle.lcap");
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
            eprintln!("skipping Direct3D 12 standard swizzle hardware test: {reason}");
            return;
        }
        panic!("swizzle capture failed: {reason}");
    }

    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("swizzle capture load failed: {error}"));
    let (texture_id, _) = capture
        .resources
        .iter()
        .find_map(|(id, entry)| match &entry.resource.kind {
            md::ResourceKind::Texture(texture)
                if texture.layout == md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE =>
            {
                Some((*id, texture))
            }
            _ => None,
        })
        .expect("capture holds the 64KB standard swizzle texture");
    let frames: Vec<u32> = capture.frame_indices().into_iter().take(2).collect();
    assert_eq!(frames.len(), 2, "capture must hold two frames");
    let mut writes = 0usize;
    for &frame in &frames {
        let frame_entry = capture.frames.get(&frame).expect("captured frame exists");
        let start = capture
            .content(frame, texture_id, ContentStage::Start)
            .expect("standard swizzle texture start content is captured");
        assert_eq!(start.len(), 64 * 64 * 4);
        let start_pixels = start.as_chunks::<4>().0;
        assert!(
            start_pixels.iter().all(|pixel| pixel[3] == 255),
            "start content must match the canonical swizzled pixels"
        );
        assert!(
            start_pixels.iter().any(|pixel| pixel[0] != start[0]),
            "start content must not be a constant tile"
        );
        let frame_writes: Vec<&md::Submission> = frame_entry
            .submissions
            .iter()
            .filter(|submission| {
                matches!(
                    submission,
                    md::Submission::HostTextureWrite { resource, .. } if *resource == texture_id
                )
            })
            .collect();
        assert!(
            !frame_writes.is_empty(),
            "frame {frame} must record the mapped standard swizzle texture write"
        );
        for submission in frame_writes {
            let md::Submission::HostTextureWrite {
                resource,
                subresource,
                row_pitch,
                data,
                ..
            } = submission
            else {
                unreachable!();
            };
            assert_eq!(*resource, texture_id);
            assert_eq!(*subresource, 0);
            assert_eq!(*row_pitch, 64 * 4);
            assert_eq!(data.len(), 64 * 64 * 4);
            assert!(
                data.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255),
                "captured standard swizzle write must be canonical pixels"
            );
            writes += 1;
        }
        let end = capture
            .content(frame, texture_id, ContentStage::End)
            .expect("standard swizzle texture end content is captured");
        let last = frame_entry
            .submissions
            .iter()
            .rev()
            .find_map(|submission| match submission {
                md::Submission::HostTextureWrite { resource, data, .. }
                    if *resource == texture_id =>
                {
                    Some(data.as_slice())
                }
                _ => None,
            });
        if let Some(last) = last {
            assert_eq!(
                end, last,
                "end content of frame {frame} must match its last standard swizzle CPU write"
            );
        }
    }
    assert!(writes >= 2, "each frame must capture its CPU write");

    let replay = lampas(&registry, &["replay", &capture_arg]);
    let stdout = text(&replay.stdout);
    let stderr = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "standard swizzle replay failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains("compare identical"),
        "standard swizzle replay is not identical:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        !stdout.contains("compare unproven") && !stdout.contains("unordered"),
        "standard swizzle replay left unordered accesses:\n{stdout}"
    );
}
