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
            "lampas-d3d-async-hardware-{name}-{}",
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
    reason.contains("async commands unsupported")
        || reason.contains("tiled resources unsupported")
        || reason.contains("D3D12 runtime 1.621 not configured")
        || reason.contains("CreateDeviceFactory")
        || reason.contains("device:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
        || reason.contains("probe error:")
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

fn resource_named(capture: &lampas_direct3d::file::Capture, name: &str) -> lampas_core::ObjectId {
    capture
        .resources
        .values()
        .find(|resource| resource.name == name || resource.resource.name == name)
        .map(|resource| resource.id)
        .unwrap_or_else(|| panic!("capture holds no {name} resource"))
}

#[test]
fn async_command_capture_replay_and_query_hardware() {
    let Some(runtime) = runtime_path() else {
        eprintln!("skipping Direct3D 12 async command hardware test: runtime not configured");
        return;
    };
    let directory = TempDir::new("async");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_async_probe"));
    let target = match launch(&registry, &runtime, "async", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 async command hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("async command probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("async.lcap");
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
            eprintln!("skipping Direct3D 12 async command hardware test: {reason}");
            return;
        }
        panic!("async command capture failed: {reason}");
    }
    drop(target);

    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("async command capture load failed: {error}"));
    assert_eq!(
        capture.runtime.as_ref().map(|runtime| runtime.sdk_version),
        Some(621),
        "async command capture must use the Agility 1.621 runtime"
    );
    let frames: Vec<u32> = capture.frame_indices().into_iter().take(2).collect();
    assert_eq!(frames.len(), 2, "capture must hold two frames");
    let frame = frames[0];
    let commands: Vec<&md::Command> = capture
        .frames
        .get(&frame)
        .expect("captured frame exists")
        .commands()
        .collect();
    type CommandCheck = (&'static str, fn(&md::Command) -> bool);
    let checks: [CommandCheck; 10] = [
        ("copy-buffer-regions", |command| {
            matches!(command, md::Command::CopyBufferRegions { .. })
        }),
        ("copy-tiles-async", |command| {
            matches!(command, md::Command::CopyTilesAsync { .. })
        }),
        ("copy-texture-regions", |command| {
            matches!(command, md::Command::CopyTextureRegions { .. })
        }),
        ("copy-resources", |command| {
            matches!(command, md::Command::CopyResources { .. })
        }),
        ("resolve-subresource-region-async", |command| {
            matches!(command, md::Command::ResolveSubresourceRegionAsync { .. })
        }),
        ("resolve-query-data-async", |command| {
            matches!(command, md::Command::ResolveQueryDataAsync { .. })
        }),
        ("clear-bound-depth-stencil-view", |command| {
            matches!(command, md::Command::ClearBoundDepthStencilView { .. })
        }),
        ("clear-bound-render-target-views", |command| {
            matches!(command, md::Command::ClearBoundRenderTargetViews { .. })
        }),
        ("clear-texture-subresources", |command| {
            matches!(command, md::Command::ClearTextureSubresources { .. })
        }),
        ("fill-buffers", |command| {
            matches!(command, md::Command::FillBuffers { .. })
        }),
    ];
    for (name, check) in checks {
        assert!(
            commands.iter().any(|command| check(command)),
            "captured frame omits {name}"
        );
    }

    let copy_dest = resource_named(&capture, "async-copy-dest");
    let copy_content = capture
        .content(frame, copy_dest, ContentStage::End)
        .expect("copy destination end content");
    assert_eq!(copy_content.len(), 256);
    assert!(
        copy_content[..32].iter().copied().eq(0u8..32),
        "copy-buffer-regions first region mismatch"
    );
    assert!(
        copy_content[64..80].iter().copied().eq(16u8..32),
        "copy-buffer-regions second region mismatch"
    );
    let fill_buffer = resource_named(&capture, "async-fill-buffer");
    let fill_content = capture
        .content(frame, fill_buffer, ContentStage::End)
        .expect("fill buffer end content");
    assert_eq!(fill_content.len(), 256);
    for chunk in fill_content[..64].as_chunks::<4>().0 {
        assert_eq!(chunk, &[0xde, 0xad, 0xbe, 0xef]);
    }
    let tiled_buffer = resource_named(&capture, "async-tiled-buffer");
    assert_eq!(
        capture.resources[&tiled_buffer].resource.placement,
        md::ResourcePlacement::Reserved,
        "copy-tiles-async target must stay a reserved tiled buffer"
    );
    let mapped = capture.tile_mappings.iter().any(|(_, operation)| {
        matches!(
            operation,
            md::TileMappingOperation::Update(update) if update.resource == tiled_buffer
        )
    }) || capture.frames.values().any(|entry| {
        entry.submissions.iter().any(|submission| {
            matches!(
                submission,
                md::Submission::UpdateTileMappings { update, .. }
                    if update.resource == tiled_buffer
            )
        })
    });
    assert!(mapped, "capture omits the tiled buffer tile mapping update");
    let tile_flags: Vec<u32> = commands
        .iter()
        .filter_map(|command| match command {
            md::Command::CopyTilesAsync { flags, .. } => Some(*flags),
            _ => None,
        })
        .collect();
    assert!(
        tile_flags.contains(&2) && tile_flags.contains(&4),
        "copy-tiles-async must record both directions: {tile_flags:?}"
    );
    let tile_readback = resource_named(&capture, "async-tile-readback");
    let tile_bytes = capture
        .content(frame, tile_readback, ContentStage::End)
        .expect("tiled copy readback end content");
    assert_eq!(tile_bytes.len(), 2 * 65536);
    for (index, byte) in tile_bytes.iter().enumerate() {
        let expected = ((index * 13 + 7) % 251) as u8;
        assert_eq!(
            *byte, expected,
            "copy-tiles-async readback mismatch at byte {index}"
        );
    }
    let resources_dest = resource_named(&capture, "async-copy-resources-dest");
    let resources_content = capture
        .content(frame, resources_dest, ContentStage::End)
        .expect("copy resources destination end content");
    assert_eq!(resources_content.len(), 256);
    for (index, byte) in resources_content.iter().enumerate() {
        assert_eq!(*byte, 0xa5u8.wrapping_add(index as u8));
    }
    let cleared_texture = resource_named(&capture, "async-clear-texture");
    let cleared_content = capture
        .content(frame, cleared_texture, ContentStage::End)
        .expect("cleared texture end content");
    assert_eq!(cleared_content.len(), 8 * 8 * 16);
    for chunk in cleared_content.as_chunks::<16>().0 {
        let values: Vec<u32> = chunk
            .as_chunks::<4>()
            .0
            .iter()
            .map(|value| u32::from_le_bytes(*value))
            .collect();
        assert_eq!(values, [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444]);
    }
    let upload_texture = resource_named(&capture, "async-upload-texture");
    let uploaded = capture
        .content(frame, upload_texture, ContentStage::End)
        .expect("uploaded texture end content");
    assert_eq!(uploaded.len(), 8 * 8 * 4);
    let mut expected_upload = Vec::with_capacity(256);
    for row in 0..8 {
        for x in 0..8 {
            let index = row * 32 + x * 4;
            expected_upload.extend_from_slice(&[
                0x70u8.wrapping_add(index as u8),
                0x70u8.wrapping_add((index + 1) as u8),
                0x70u8.wrapping_add((index + 2) as u8),
                0x70u8.wrapping_add((index + 3) as u8),
            ]);
        }
    }
    assert_eq!(uploaded, expected_upload);
    let resolve_dest = resource_named(&capture, "async-resolve-destination");
    let resolved = capture
        .content(frame, resolve_dest, ContentStage::End)
        .expect("resolve destination end content");
    assert_eq!(resolved.len(), 8 * 8 * 4);
    for (index, pixel) in resolved.as_chunks::<4>().0.iter().enumerate() {
        let expected = [51u8, 102, 153, 255];
        for (channel, actual) in pixel.iter().enumerate() {
            assert!(
                actual.abs_diff(expected[channel]) <= 1,
                "resolved pixel {index} channel {channel} {actual} != {}",
                expected[channel]
            );
        }
    }
    let clear_target = resource_named(&capture, "async-clear-target");
    let cleared_target = capture
        .content(frame, clear_target, ContentStage::End)
        .expect("clear target end content");
    assert_eq!(cleared_target.len(), 8 * 8 * 4);
    for pixel in cleared_target.as_chunks::<4>().0 {
        let expected = [230u8, 204, 26, 128];
        for (channel, actual) in pixel.iter().enumerate() {
            assert!(
                actual.abs_diff(expected[channel]) <= 2,
                "bound clear target channel {channel} {actual} != {}",
                expected[channel]
            );
        }
    }
    let clear_depth = resource_named(&capture, "async-clear-depth");
    let cleared_depth = capture
        .content(frame, clear_depth, ContentStage::End)
        .expect("clear depth end content");
    assert_eq!(cleared_depth.len(), 8 * 8 * 4);
    for chunk in cleared_depth.as_chunks::<4>().0 {
        let depth = f32::from_le_bytes(*chunk);
        assert!((depth - 0.5).abs() <= 1.0e-6, "depth clear {depth} != 0.5");
    }

    let events = run_ok(
        &registry,
        &runtime,
        &["events", &capture_arg, "--frame", &frame.to_string()],
        "async command events",
    );
    for name in [
        "copy-buffer-regions",
        "copy-tiles-async",
        "fill-buffers",
        "copy-resources",
        "clear-texture-subresources",
        "copy-texture-regions",
        "resolve-region-async",
        "clear-bound-render-targets",
        "clear-bound-depth-stencil",
        "resolve-query-async",
    ] {
        assert!(
            events.contains(name),
            "events report omits {name}:\n{events}"
        );
    }
    let validate = run_ok(
        &registry,
        &runtime,
        &["validate", &capture_arg],
        "async command capture validation",
    );
    assert!(
        validate.contains("runtimeSdkVersion 621"),
        "validate omits runtime version:\n{validate}"
    );
    let replay = run_ok(
        &registry,
        &runtime,
        &[
            "replay",
            &capture_arg,
            "--frame",
            &frame.to_string(),
            "--validate",
        ],
        "async command replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "async command replay is not identical and clean:\n{replay}"
    );
}
