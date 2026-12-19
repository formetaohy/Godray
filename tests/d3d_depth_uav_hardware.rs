#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use lampas_model::ContentStage;
use lampas_model::direct3d as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-depth-uav-hardware-{name}-{}",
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

fn compile_shader(directory: &Path) -> Result<(), String> {
    let dxc = dxc().ok_or_else(|| "dxc is not installed".to_owned())?;
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("d3d_depth_uav_probe.hlsl");
    for (output, define) in [
        ("depth_uav_float.dxil", None),
        ("depth_uav_stencil.dxil", Some("STENCIL_PLANE")),
        ("depth_uav_uint2.dxil", Some("DEPTH_UINT2")),
    ] {
        let path = directory.join(output);
        let mut command = Command::new(&dxc);
        command.arg("-T").arg("cs_6_6").arg("-E").arg("main");
        if let Some(define) = define {
            command.arg(format!("-D{define}"));
        }
        let result = command
            .arg(&source)
            .arg("-Fo")
            .arg(&path)
            .output()
            .map_err(|error| format!("dxc launch failed: {error}"))?;
        if !result.status.success() {
            return Err(format!("dxc failed: {}", text(&result.stderr)));
        }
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
    shaders: &Path,
    name: &str,
    probe: &Path,
) -> Result<Target, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_D3D12_RUNTIME", runtime)
        .env("LAMPAS_PROBE_D3D12_RUNTIME", runtime)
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
    reason.contains("depth uav unsupported")
        || reason.contains("D3D12 runtime 1.621 not configured")
        || reason.contains("CreateDeviceFactory")
        || reason.contains("dxc is not installed")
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

fn f32_values(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect()
}

fn u16_values(bytes: &[u8]) -> Vec<u16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_le_bytes(*chunk))
        .collect()
}

#[test]
fn depth_uav_capture_replay_content_and_query_hardware() {
    let Some(runtime) = runtime_path() else {
        eprintln!("skipping Direct3D 12 depth UAV hardware test: runtime not configured");
        return;
    };
    let directory = TempDir::new("depth-uav");
    if let Err(reason) = compile_shader(directory.path()) {
        eprintln!("skipping Direct3D 12 depth UAV hardware test: {reason}");
        return;
    }
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_depth_uav_probe"));
    let target = match launch(&registry, &runtime, directory.path(), "depth-uav", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 depth UAV hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("depth UAV probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("depth-uav.lcap");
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
            eprintln!("skipping Direct3D 12 depth UAV hardware test: {reason}");
            return;
        }
        panic!("depth UAV capture failed: {reason}");
    }
    drop(target);
    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("depth UAV capture load failed: {error}"));
    let capabilities = capture
        .depth_uav
        .expect("capture records depth UAV capability");
    assert!(
        capabilities.supported,
        "capture device must support depth UAV"
    );
    let frames: Vec<u32> = capture.frame_indices().into_iter().take(2).collect();
    assert_eq!(frames.len(), 2, "capture must hold two frames");

    let resource_named = |name: &str| {
        capture
            .resources
            .values()
            .find(|resource| resource.name == name)
            .map(|resource| resource.id)
            .unwrap_or_else(|| panic!("capture holds no {name} resource"))
    };
    let depth32 = resource_named("depth-uav-float");
    let depth16 = resource_named("depth-uav-16");
    let depth_stencil = capture
        .resources
        .values()
        .find(|resource| resource.name == "depth-uav-d32s8")
        .map(|resource| resource.id);
    for resource in [depth32, depth16] {
        let desc = &capture.resources[&resource].resource;
        assert!(
            desc.supports_depth_uav(),
            "resource #{} must identify as a depth UAV texture",
            resource.raw()
        );
        assert!(desc.is_depth_stencil());
        assert!(desc.allows_unordered_access());
    }
    if let Some(depth_stencil) = depth_stencil {
        let desc = &capture.resources[&depth_stencil].resource;
        assert!(
            desc.supports_depth_uav(),
            "resource #{} must identify as a depth UAV texture",
            depth_stencil.raw()
        );
        assert!(desc.is_depth_stencil());
        assert!(desc.allows_unordered_access());
        assert_eq!(
            desc.plane_count(),
            2,
            "D32S8 depth-stencil resource must expose depth and stencil planes"
        );
    } else {
        eprintln!(
            "skipping D32S8 depth UAV assertions: the device does not support D32S8 plane UAVs"
        );
    }
    assert!(
        capture.descriptors.values().any(|descriptor| {
            matches!(
                descriptor,
                md::Descriptor::UnorderedAccessView {
                    resource: Some(id),
                    desc: Some(desc),
                    ..
                } if *id == depth32 && desc.format == 41
            )
        }),
        "capture lacks the R32_FLOAT depth UAV"
    );
    assert!(
        capture.descriptors.values().any(|descriptor| {
            matches!(
                descriptor,
                md::Descriptor::UnorderedAccessView {
                    resource: Some(id),
                    desc: Some(desc),
                    ..
                } if *id == depth16 && desc.format == 56
            )
        }),
        "capture lacks the R16_UNORM depth UAV"
    );
    if let Some(depth_stencil) = depth_stencil
        && capabilities.d32s8_interleaved
    {
        assert!(
            capture.descriptors.values().any(|descriptor| {
                matches!(
                    descriptor,
                    md::Descriptor::UnorderedAccessView {
                        resource: Some(id),
                        desc: Some(desc),
                        ..
                    } if *id == depth_stencil
                        && desc.format == 17
                        && matches!(
                            desc.dimension,
                            md::UavDimension::Texture2D { plane_slice: 0, .. }
                        )
                )
            }),
            "capture lacks the interleaved R32G32_UINT D32S8 depth UAV"
        );
    } else if let Some(depth_stencil) = depth_stencil {
        for (format, plane) in [(21u32, 0u32), (22u32, 1u32)] {
            assert!(
                capture.descriptors.values().any(|descriptor| {
                    matches!(
                        descriptor,
                        md::Descriptor::UnorderedAccessView {
                            resource: Some(id),
                            desc: Some(desc),
                            ..
                        } if *id == depth_stencil
                            && desc.format == format
                            && matches!(
                                desc.dimension,
                                md::UavDimension::Texture2D { plane_slice, .. }
                                    if plane_slice == plane
                            )
                    )
                }),
                "capture lacks the separate D32S8 plane {plane} UAV format {format}"
            );
        }
    }

    let mut depth32_event = None;
    let mut depth16_event = None;
    let mut depth_stencil_event = None;
    for &frame in &frames {
        let commands: Vec<&md::Command> = capture
            .frames
            .get(&frame)
            .expect("captured frame exists")
            .commands()
            .collect();
        if frame == frames[0] {
            for (index, command) in commands.iter().enumerate() {
                let md::Command::SetComputeRootDescriptorTable {
                    root_parameter: 1,
                    base,
                } = command
                else {
                    continue;
                };
                let next = commands.get(index + 1);
                let Some(md::Command::Dispatch { .. }) = next else {
                    continue;
                };
                match capture.descriptors_for_frame(frame).get(base) {
                    Some(md::Descriptor::UnorderedAccessView {
                        resource: Some(id), ..
                    }) if *id == depth32 => depth32_event = Some(index as u32 + 2),
                    Some(md::Descriptor::UnorderedAccessView {
                        resource: Some(id), ..
                    }) if *id == depth16 => depth16_event = Some(index as u32 + 2),
                    Some(md::Descriptor::UnorderedAccessView {
                        resource: Some(id), ..
                    }) if depth_stencil == Some(*id) => {
                        depth_stencil_event = Some(index as u32 + 2)
                    }
                    _ => {}
                }
            }
        }
        let depth32_content = capture
            .content(frame, depth32, ContentStage::End)
            .expect("captured depth32 end content");
        assert_eq!(depth32_content.len(), 8 * 8 * 4);
        let values = f32_values(depth32_content);
        let base = values[0];
        for (index, value) in values.iter().enumerate() {
            let expected = base + index as f32 / 256.0;
            assert!(
                (value - expected).abs() <= 1.0e-5,
                "frame {frame} depth32 texel {index}: {value} != {expected}"
            );
        }
        assert!(
            (1.0 / 256.0..=1.0 / 256.0 + 0.6 + 1.0e-5).contains(&base),
            "frame {frame} depth32 base {base} is outside shader range"
        );

        let depth16_content = capture
            .content(frame, depth16, ContentStage::End)
            .expect("captured depth16 end content");
        assert_eq!(depth16_content.len(), 8 * 8 * 2);
        let raw = u16_values(depth16_content);
        let base16 = f64::from(raw[0]) / 65535.0;
        for (index, value) in raw.iter().enumerate() {
            let expected = base16 + index as f64 / 256.0;
            let actual = f64::from(*value) / 65535.0;
            assert!(
                (actual - expected).abs() <= 2.0 / 65535.0,
                "frame {frame} depth16 texel {index}: {value} != {expected}"
            );
        }
        assert_ne!(
            capture.content(frame, depth32, ContentStage::Start),
            capture.content(frame, depth32, ContentStage::End),
            "frame {frame} depth UAV write must change captured content"
        );

        if let Some(depth_stencil) = depth_stencil {
            let d32s8_content = capture
                .content(frame, depth_stencil, ContentStage::End)
                .expect("captured D32S8 end content");
            assert_eq!(
                d32s8_content.len(),
                8 * 8 * 4 + 8 * 8,
                "frame {frame} D32S8 content must hold depth and stencil planes"
            );
            let depth_values = f32_values(&d32s8_content[..8 * 8 * 4]);
            let depth_base = depth_values[0];
            for (index, value) in depth_values.iter().enumerate() {
                let expected = depth_base + index as f32 / 256.0;
                assert!(
                    (value - expected).abs() <= 1.0e-5,
                    "frame {frame} D32S8 depth texel {index}: {value} != {expected}"
                );
            }
            assert!(
                (1.0 / 256.0..=1.0 / 256.0 + 0.6 + 1.0e-5).contains(&depth_base),
                "frame {frame} D32S8 depth base {depth_base} is outside shader range"
            );
            let stencil = &d32s8_content[8 * 8 * 4..];
            assert_eq!(stencil.len(), 8 * 8);
            let stencil_base = u32::from(stencil[0]);
            for (index, value) in stencil.iter().enumerate() {
                let expected = (stencil_base + index as u32 * 3) & 0xff;
                assert_eq!(
                    u32::from(*value),
                    expected,
                    "frame {frame} D32S8 stencil texel {index}"
                );
            }
            assert_ne!(
                capture.content(frame, depth_stencil, ContentStage::Start),
                capture.content(frame, depth_stencil, ContentStage::End),
                "frame {frame} D32S8 UAV write must change captured content"
            );
        }
    }
    let depth32_event = depth32_event.expect("capture holds a depth32 UAV dispatch");
    let depth16_event = depth16_event.expect("capture holds a depth16 UAV dispatch");
    let depth_stencil_event = if depth_stencil.is_some() {
        Some(depth_stencil_event.expect("capture holds a D32S8 UAV dispatch"))
    } else {
        None
    };

    let summary = run_ok(
        &registry,
        &runtime,
        &["summary", &capture_arg],
        "depth UAV summary",
    );
    assert!(
        summary.contains("depthUav supported"),
        "summary omits the depth UAV capability:\n{summary}"
    );
    assert!(
        summary.contains(if capabilities.d32s8_interleaved {
            "d32s8Layout interleaved"
        } else {
            "d32s8Layout separate"
        }),
        "summary omits the D32S8 layout:\n{summary}"
    );
    run_ok(
        &registry,
        &runtime,
        &["validate", &capture_arg],
        "depth UAV capture validation",
    );
    let frame_arg = frames[0].to_string();
    let depth32_arg = depth32.raw().to_string();
    let depth16_arg = depth16.raw().to_string();
    let event_arg = depth32_event.to_string();
    let draw = run_ok(
        &registry,
        &runtime,
        &["draw", &capture_arg, "--frame", &frame_arg, &event_arg],
        "depth UAV draw report",
    );
    assert!(
        draw.contains("binding stage=cs kind=uav") && draw.contains("format=R32_SFLOAT"),
        "draw report omits the depth UAV binding:\n{draw}"
    );
    let draw = run_ok(
        &registry,
        &runtime,
        &[
            "draw",
            &capture_arg,
            "--frame",
            &frame_arg,
            &depth16_event.to_string(),
        ],
        "depth16 UAV draw report",
    );
    assert!(
        draw.contains("format=R16_UNORM"),
        "draw report omits the depth16 UAV format:\n{draw}"
    );
    let stats = run_ok(
        &registry,
        &runtime,
        &[
            "stats",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--resource",
            &depth32_arg,
        ],
        "depth UAV stats",
    );
    assert!(
        stats.contains("aspect=depth") && stats.contains("channel depth"),
        "stats omit the depth channel:\n{stats}"
    );
    let stats = run_ok(
        &registry,
        &runtime,
        &[
            "stats",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--resource",
            &depth16_arg,
        ],
        "depth16 UAV stats",
    );
    assert!(
        stats.contains("format=VK_FORMAT_D16_UNORM") && stats.contains("nonzero=64"),
        "stats omit the depth16 values:\n{stats}"
    );
    if let Some(depth_stencil) = depth_stencil {
        let depth_stencil_arg = depth_stencil.raw().to_string();
        let depth_stencil_event = depth_stencil_event.expect("capture holds a D32S8 UAV dispatch");
        let stats = run_ok(
            &registry,
            &runtime,
            &[
                "stats",
                &capture_arg,
                "--frame",
                &frame_arg,
                "--resource",
                &depth_stencil_arg,
                "--aspect",
                "depth",
            ],
            "D32S8 depth stats",
        );
        assert!(
            stats.contains("aspect=depth") && stats.contains("channel depth"),
            "stats omit the D32S8 depth channel:\n{stats}"
        );
        let stats = run_ok(
            &registry,
            &runtime,
            &[
                "stats",
                &capture_arg,
                "--frame",
                &frame_arg,
                "--resource",
                &depth_stencil_arg,
                "--aspect",
                "stencil",
            ],
            "D32S8 stencil stats",
        );
        assert!(
            stats.contains("aspect=stencil") && stats.contains("channel stencil"),
            "stats omit the D32S8 stencil channel:\n{stats}"
        );
        let draw = run_ok(
            &registry,
            &runtime,
            &[
                "draw",
                &capture_arg,
                "--frame",
                &frame_arg,
                &depth_stencil_event.to_string(),
            ],
            "D32S8 UAV draw report",
        );
        assert!(
            draw.contains("binding stage=cs kind=uav"),
            "draw report omits the D32S8 UAV binding:\n{draw}"
        );
        let raw = directory.path().join("d32s8-event.raw");
        let raw_arg = raw.to_string_lossy().into_owned();
        run_ok(
            &registry,
            &runtime,
            &[
                "content",
                &capture_arg,
                "--frame",
                &frame_arg,
                "--resource",
                &depth_stencil_arg,
                "--event",
                &depth_stencil_event.to_string(),
                "--out",
                &raw_arg,
                "--force",
            ],
            "D32S8 event content",
        );
        let d32s8_end = capture
            .content(frames[0], depth_stencil, ContentStage::End)
            .unwrap();
        assert_eq!(
            std::fs::read(&raw).expect("D32S8 event content file"),
            d32s8_end,
            "D32S8 content after its dispatch must match captured end content"
        );
        for (aspect, expected, name) in [
            ("depth", &d32s8_end[..8 * 8 * 4], "d32s8-depth.raw"),
            ("stencil", &d32s8_end[8 * 8 * 4..], "d32s8-stencil.raw"),
        ] {
            let path = directory.path().join(name);
            let path_arg = path.to_string_lossy().into_owned();
            run_ok(
                &registry,
                &runtime,
                &[
                    "content",
                    &capture_arg,
                    "--frame",
                    &frame_arg,
                    "--resource",
                    &depth_stencil_arg,
                    "--aspect",
                    aspect,
                    "--out",
                    &path_arg,
                    "--force",
                ],
                &format!("D32S8 {aspect} content export"),
            );
            assert_eq!(
                std::fs::read(&path).expect("D32S8 aspect export file"),
                expected,
                "D32S8 {aspect} export must contain the captured plane bytes"
            );
        }
    }
    let raw = directory.path().join("depth32-event.raw");
    let raw_arg = raw.to_string_lossy().into_owned();
    run_ok(
        &registry,
        &runtime,
        &[
            "content",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--resource",
            &depth32_arg,
            "--event",
            &event_arg,
            "--out",
            &raw_arg,
            "--force",
        ],
        "depth UAV event content",
    );
    assert_eq!(
        std::fs::read(&raw).expect("event content file"),
        capture
            .content(frames[0], depth32, ContentStage::End)
            .unwrap(),
        "depth UAV content after its dispatch must match captured end content"
    );
    let replay = run_ok(
        &registry,
        &runtime,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "depth UAV replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validation errors 0"),
        "depth UAV replay is not identical and clean:\n{replay}"
    );
}
