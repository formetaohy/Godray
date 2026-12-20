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
            "lampas-d3d-byte-offset-hardware-{name}-{}",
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
    let mut candidates = Vec::new();
    if let Ok(Some(configured)) =
        lampas_environment::configured_path(lampas_environment::Component::Dxc)
        && let Some(directory) = configured.parent()
    {
        candidates.push(directory.join("dxc.exe"));
    }
    candidates.push(PathBuf::from("dxc.exe"));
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
        .join("d3d_byte_offset_probe.hlsl");
    let output = directory.join("byte_offset.dxil");
    let result = Command::new(&dxc)
        .arg("-T")
        .arg("cs_6_6")
        .arg("-E")
        .arg("main")
        .arg(&source)
        .arg("-Fo")
        .arg(&output)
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
    reason.contains("unsupported")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
}

#[test]
fn byte_offset_buffer_views_capture_replay_and_query_hardware() {
    let Some(runtime) = runtime_path() else {
        eprintln!("skipping Direct3D 12 byte-offset view hardware test: runtime is not configured");
        return;
    };
    let directory = TempDir::new("capture");
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&shaders).unwrap();
    if let Err(reason) = compile_shader(&shaders) {
        eprintln!("skipping Direct3D 12 byte-offset view hardware test: {reason}");
        return;
    }
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_byte_offset_probe"));
    let target = match launch(&registry, &runtime, &shaders, "byte-offset", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 byte-offset view hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("byte-offset probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("byte-offset.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &runtime,
        &[
            "capture",
            "--target",
            &target.name,
            "--frames",
            "1",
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
            eprintln!("skipping Direct3D 12 byte-offset view hardware test: {reason}");
            return;
        }
        panic!("byte-offset capture failed: {reason}");
    }
    drop(target);
    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("byte-offset capture load failed: {error}"));
    assert_eq!(
        capture.byte_offset_views,
        Some(md::ByteOffsetViewsSupport { supported: true })
    );
    let srv = capture
        .descriptors
        .values()
        .find_map(|descriptor| match descriptor {
            md::Descriptor::ShaderResourceView {
                desc:
                    Some(md::SrvDesc {
                        dimension:
                            md::SrvDimension::BufferByteOffset {
                                offset,
                                size,
                                structure_byte_stride,
                                flags,
                            },
                        ..
                    }),
                ..
            } => Some((*offset, *size, *structure_byte_stride, *flags)),
            _ => None,
        })
        .expect("capture holds a byte-offset SRV descriptor");
    assert_eq!(srv, (16, 16, 0, 0));
    let uav = capture
        .descriptors
        .values()
        .find_map(|descriptor| match descriptor {
            md::Descriptor::UnorderedAccessView {
                desc:
                    Some(md::UavDesc {
                        dimension:
                            md::UavDimension::BufferByteOffset {
                                offset,
                                size,
                                structure_byte_stride,
                                counter_offset,
                                flags,
                            },
                        ..
                    }),
                ..
            } => Some((
                *offset,
                *size,
                *structure_byte_stride,
                *counter_offset,
                *flags,
            )),
            _ => None,
        })
        .expect("capture holds a byte-offset UAV descriptor");
    assert_eq!(uav, (32, 16, 0, 0, 0));
    let frame = *capture.frames.keys().next().expect("capture holds a frame");
    let output_id = capture
        .resources
        .iter()
        .find(|(_, resource)| resource.name == "byte-offset-output")
        .map(|(id, _)| *id)
        .expect("capture holds byte-offset-output");
    let input_id = capture
        .resources
        .iter()
        .find(|(_, resource)| resource.name == "byte-offset-input")
        .map(|(id, _)| *id)
        .expect("capture holds byte-offset-input");
    let content = capture
        .content(frame, output_id, ContentStage::End)
        .or_else(|| capture.content(frame, output_id, ContentStage::Start))
        .expect("capture holds output buffer content");
    assert_eq!(content.len(), 64);
    let values: Vec<f32> = content[32..48]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect();
    assert_eq!(values, vec![11.0, 13.0, 15.0, 17.0]);
    assert!(
        capture
            .content(frame, output_id, ContentStage::Start)
            .is_some(),
        "capture holds output start content"
    );
    let summary = lampas(&registry, &runtime, &["summary", &capture_arg]);
    let summary_text = text(&summary.stdout);
    assert!(
        summary.status.success() && summary_text.contains("byteOffsetViews supported"),
        "summary lacks byte-offset capability:\n{summary_text}"
    );
    let summary_json = lampas(&registry, &runtime, &["summary", &capture_arg, "--json"]);
    let parsed: serde_json::Value = serde_json::from_slice(&summary_json.stdout)
        .unwrap_or_else(|error| panic!("invalid summary json: {error}"));
    assert_eq!(parsed["byte_offset_views"], true);
    let validation = lampas(&registry, &runtime, &["validate", &capture_arg]);
    assert!(
        validation.status.success(),
        "capture validation failed:\nstdout:{}\nstderr:{}",
        text(&validation.stdout),
        text(&validation.stderr)
    );
    let events = lampas(
        &registry,
        &runtime,
        &["events", &capture_arg, "--draws", "--json"],
    );
    let events_json: serde_json::Value = serde_json::from_slice(&events.stdout)
        .unwrap_or_else(|error| panic!("invalid events json: {error}"));
    let dispatch = events_json["events"][0]["id"]
        .as_u64()
        .expect("capture holds a dispatch event");
    let draw = lampas(
        &registry,
        &runtime,
        &["draw", &capture_arg, &dispatch.to_string()],
    );
    let draw_text = text(&draw.stdout);
    assert!(
        draw.status.success()
            && draw_text.contains("byteOffset size=16")
            && draw_text.contains("offset=16")
            && draw_text.contains("offset=32"),
        "draw report lacks byte-offset binding details:\n{draw_text}"
    );
    let frame_arg = frame.to_string();
    for (resource, expected) in [(input_id, "ranges=16+16:"), (output_id, "ranges=32+16:")] {
        let label = format!("{} usage", resource.raw());
        for dynamic in [false, true] {
            let mut arguments = vec![
                "usage".to_owned(),
                capture_arg.clone(),
                resource.raw().to_string(),
                "--frame".to_owned(),
                frame_arg.clone(),
            ];
            if dynamic {
                arguments.push("--dynamic".to_owned());
            }
            let borrowed: Vec<&str> = arguments.iter().map(String::as_str).collect();
            let usage = lampas(&registry, &runtime, &borrowed);
            let usage_text = text(&usage.stdout);
            assert!(
                usage.status.success() && usage_text.contains(expected),
                "{label} dynamic={dynamic} lacks byte-offset range {expected}:\nstdout:{usage_text}\nstderr:{}",
                text(&usage.stderr)
            );
        }
    }
    let replay = lampas(&registry, &runtime, &["replay", &capture_arg, "--validate"]);
    let replay_text = text(&replay.stdout);
    let replay_error = text(&replay.stderr);
    assert!(
        replay.status.success()
            && replay_text.contains("compare identical")
            && replay_text.contains("validation errors 0"),
        "byte-offset replay failed:\nstdout:{replay_text}\nstderr:{replay_error}"
    );
}
