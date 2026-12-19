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
            "lampas-d3d11-sparse-hardware-{name}-{}",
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
    reason.contains("tiled resources unsupported")
        || reason.contains("device:")
        || reason.contains("probe error:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
}

fn tile_pattern(tag: u8) -> Vec<u8> {
    let mut data = vec![0u8; 65536];
    for (index, byte) in data.iter_mut().enumerate() {
        *byte = tag
            .wrapping_mul(31)
            .wrapping_add((index % 251) as u8)
            .wrapping_add((index / 997) as u8);
    }
    data
}

fn buffer_flags(desc: &md::ResourceDesc) -> Option<u32> {
    match &desc.kind {
        md::ResourceKind::Buffer(buffer) => Some(buffer.misc_flags),
        _ => None,
    }
}

fn texture_flags(desc: &md::ResourceDesc) -> Option<u32> {
    match &desc.kind {
        md::ResourceKind::Texture2D(texture) => Some(texture.misc_flags),
        _ => None,
    }
}

#[test]
fn tiled_resource_capture_and_replay_hardware() {
    let directory = TempDir::new("capture");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d11_sparse_probe"));
    let target = match launch(&registry, "sparse", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 11 tiled resource hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("tiled resource probe launch failed: {reason}"),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(log) = output_log(&registry, &target.name) {
            if log.lines().any(|line| line.contains("probe ready")) {
                break;
            }
            if let Some(line) = log.lines().find(|line| line.contains("probe error:")) {
                if skip(line) {
                    eprintln!("skipping Direct3D 11 tiled resource hardware test: {line}");
                    return;
                }
                panic!("tiled resource probe failed: {line}");
            }
        }
        if Instant::now() >= deadline {
            let log = output_log(&registry, &target.name).unwrap_or_default();
            panic!("tiled resource probe never became ready:\n{log}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let capture_path = directory.path().join("sparse.lcap");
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
            eprintln!("skipping Direct3D 11 tiled resource hardware test: {reason}");
            return;
        }
        panic!("tiled resource capture failed: {reason}");
    }

    let capture =
        lampas_direct3d::d3d11::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("tiled resource capture load failed: {error}"));
    let frame = capture.select_frame(None).unwrap();
    assert!(
        capture
            .tile_operations
            .iter()
            .any(|(_, operation)| matches!(
                operation,
                md::TileOperation::Resize { new_size, .. } if *new_size == 8 * 65536
            )),
        "capture did not record the tile pool resize"
    );
    assert!(
        capture
            .tile_operations
            .iter()
            .any(|(_, operation)| matches!(operation, md::TileOperation::Update(_))),
        "capture did not record tile mapping updates"
    );
    assert!(
        capture
            .tile_operations
            .iter()
            .any(|(_, operation)| matches!(operation, md::TileOperation::Copy(_))),
        "capture did not record tile mapping copies"
    );
    let tiled_buffer = capture
        .resources
        .values()
        .find(|entry| buffer_flags(&entry.resource).is_some_and(|flags| flags & 0x4_0000 != 0))
        .map(|entry| entry.id)
        .expect("captured tiled buffer");
    let readback = capture
        .resources
        .values()
        .find(|entry| {
            matches!(
                &entry.resource.kind,
                md::ResourceKind::Buffer(buffer)
                    if buffer.misc_flags == 0 && buffer.byte_width == 65536
            )
        })
        .map(|entry| entry.id)
        .expect("captured readback buffer");
    let tiled_texture = capture
        .resources
        .values()
        .find(|entry| texture_flags(&entry.resource).is_some_and(|flags| flags & 0x4_0000 != 0))
        .map(|entry| entry.id)
        .expect("captured tiled texture");
    let tile_pools: Vec<_> = capture
        .resources
        .values()
        .filter(|entry| buffer_flags(&entry.resource).is_some_and(|flags| flags & 0x2_0000 != 0))
        .map(|entry| entry.id)
        .collect();
    assert_eq!(tile_pools.len(), 2, "probe creates two tile pools");
    let pool_content = tile_pools
        .iter()
        .filter_map(|pool| {
            capture
                .content(frame, *pool, ContentStage::End)
                .map(|data| (*pool, data))
        })
        .collect::<Vec<_>>();
    assert_eq!(pool_content.len(), 1, "buffer tile pool is snapshotted");
    assert_eq!(pool_content[0].1.len(), 8 * 65536);

    let expected = tile_pattern(2);
    let readback_content = capture
        .content(frame, readback, ContentStage::End)
        .expect("readback end content");
    assert_eq!(readback_content, expected.as_slice());
    let buffer_start = capture
        .content(frame, tiled_buffer, ContentStage::Start)
        .expect("tiled buffer start content");
    let buffer_end = capture
        .content(frame, tiled_buffer, ContentStage::End)
        .expect("tiled buffer end content");
    assert_eq!(buffer_start.len(), 4 * 65536);
    assert_eq!(buffer_end.len(), 4 * 65536);
    assert_eq!(
        &buffer_start[..65536],
        tile_pattern(1).as_slice(),
        "copied tile mapping content is captured at frame start"
    );
    assert_eq!(
        &buffer_start[65536..2 * 65536],
        tile_pattern(1).as_slice(),
        "tiled buffer second tile is captured"
    );
    assert_eq!(
        &buffer_end[3 * 65536..4 * 65536],
        tile_pattern(0xc3).as_slice(),
        "frame tile update is captured at frame end"
    );
    let texture_size = lampas_direct3d::d3d11::canonical_size(
        &capture.resources[&tiled_texture].resource,
    )
    .unwrap() as usize;
    let texture_start = capture
        .content(frame, tiled_texture, ContentStage::Start)
        .expect("tiled texture start content");
    let texture_end = capture
        .content(frame, tiled_texture, ContentStage::End)
        .expect("tiled texture end content");
    assert_eq!(texture_start.len(), texture_size);
    assert_eq!(texture_end.len(), texture_size);

    let replay = lampas(&registry, &["replay", &capture_arg, "--validate"]);
    let replay_text = text(&replay.stdout);
    let replay_error = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "tiled replay failed:\nstdout:{replay_text}\nstderr:{replay_error}"
    );
    assert!(
        replay_text.contains("compare identical"),
        "tiled replay did not match:\n{replay_text}"
    );
    assert!(
        replay_text.contains("validation errors 0"),
        "tiled replay validation reported errors:\n{replay_text}"
    );

    let exported = directory.path().join("readback.raw");
    let readback_arg = readback.raw().to_string();
    let exported_arg = exported.to_string_lossy().into_owned();
    let content = lampas(
        &registry,
        &[
            "content",
            &capture_arg,
            "--resource",
            &readback_arg,
            "--stage",
            "end",
            "--out",
            &exported_arg,
        ],
    );
    assert!(
        content.status.success(),
        "readback content export failed:\nstdout:{}\nstderr:{}",
        text(&content.stdout),
        text(&content.stderr)
    );
    let bytes = std::fs::read(&exported).expect("exported readback");
    assert_eq!(bytes, expected);

    let validate = lampas(&registry, &["validate", &capture_arg]);
    assert!(
        validate.status.success(),
        "capture validation failed:\nstdout:{}\nstderr:{}",
        text(&validate.stdout),
        text(&validate.stderr)
    );
    assert!(
        text(&validate.stdout).contains("tileOperations "),
        "{}",
        text(&validate.stdout)
    );
}
