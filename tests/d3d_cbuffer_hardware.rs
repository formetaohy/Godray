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
            "lampas-d3d-cbuffer-hardware-{name}-{}",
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

fn launch(registry: &Path, name: &str, shaders: &Path, mode: &str) -> Result<Target, String> {
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_cbuffer_probe"));
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER_DIR", shaders)
        .env("LAMPAS_PROBE_MODE", mode)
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
    reason.contains("cbuffer arrays unsupported")
        || reason.contains("device:")
        || reason.contains("probe error:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
        || reason.contains("reading ")
}

fn run_ok(registry: &Path, arguments: &[&str], label: &str) -> String {
    let output = lampas(registry, arguments);
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(
        output.status.success(),
        "{label} failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    stdout
}

#[test]
fn readonly_uav_capture_reuses_content_and_replays_hardware() {
    let shaders = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("crates")
        .join("lampas-shader")
        .join("tests")
        .join("fixtures");
    let directory = TempDir::new("readonly");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match launch(&registry, "readonly-probe", &shaders, "readonly") {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 readonly UAV hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("readonly UAV probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("readonly.lcap");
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
            eprintln!("skipping Direct3D 12 readonly UAV hardware test: {reason}");
            return;
        }
        panic!("readonly UAV capture failed: {reason}");
    }
    drop(target);
    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("readonly capture load failed: {error}"));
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
    let input = resource_named("readonly-input");
    let output = resource_named("probe-output");
    for &frame in &frames {
        assert!(
            capture.content_reuses_start.contains(&(frame, input)),
            "read-only UAV input was not reused in frame {frame}"
        );
        assert!(
            !capture.content_reuses_start.contains(&(frame, output)),
            "written UAV output was marked reused in frame {frame}"
        );
        assert!(
            capture
                .content(frame, output, ContentStage::End)
                .is_some_and(|content| content.len() >= 4),
            "frame {frame} lacks output content"
        );
    }
    let stats = lampas_direct3d::file::content_capture_stats(&capture);
    assert!(
        stats.reused >= 2 && stats.reused_bytes > 0,
        "readonly UAV capture must report reused content statistics: {stats:?}"
    );
    assert_eq!(
        capture
            .content_reuses
            .get(&(frames[1], input, ContentStage::Start)),
        Some(&lampas_model::ContentSource::new(
            frames[0],
            ContentStage::Start
        )),
        "second captured frame must reuse the earlier frame baseline for the read-only UAV input"
    );
    for &frame in &frames {
        let replay = run_ok(
            &registry,
            &[
                "replay",
                &capture_arg,
                "--frame",
                &frame.to_string(),
                "--validate",
            ],
            "readonly UAV replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validation errors 0"),
            "readonly UAV replay of frame {frame} is not clean:\n{replay}"
        );
    }
}

#[test]
fn constant_buffer_array_capture_reflection_constants_and_replay_hardware() {
    let shaders = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("crates")
        .join("lampas-shader")
        .join("tests")
        .join("fixtures");
    for (mode, expected_array) in [("fixed", "2"), ("unbounded", "4294967295")] {
        let directory = TempDir::new(mode);
        let registry = directory.path().join("registry");
        std::fs::create_dir_all(&registry).unwrap();
        let target_name = format!("cbuffer-{mode}");
        let target = match launch(&registry, &target_name, &shaders, mode) {
            Ok(target) => target,
            Err(reason) if skip(&reason) => {
                eprintln!("skipping Direct3D 12 cbuffer array hardware test: {reason}");
                return;
            }
            Err(reason) => panic!("cbuffer probe launch failed: {reason}"),
        };
        let capture_path = directory.path().join(format!("{mode}.lcap"));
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
                eprintln!("skipping Direct3D 12 cbuffer array hardware test: {reason}");
                return;
            }
            panic!("{mode} cbuffer capture failed: {reason}");
        }
        drop(target);
        let capture = lampas_direct3d::file::Capture::load(
            &capture_path,
            lampas_format::Verification::Complete,
        )
        .unwrap_or_else(|error| panic!("{mode} capture load failed: {error}"));
        let frames: Vec<u32> = capture.frame_indices().into_iter().take(2).collect();
        assert_eq!(frames.len(), 2, "capture must hold two {mode} frames");
        assert!(
            !capture.content_reuses_start.is_empty(),
            "{mode} capture must reuse read-only constant buffer start content"
        );
        let reused_stats = lampas_direct3d::file::content_capture_stats(&capture);
        assert!(
            reused_stats.reused > 0 && reused_stats.reused_bytes > 0,
            "{mode} capture must report content reuse statistics: {reused_stats:?}"
        );
        let resource_named = |name: &str| {
            capture
                .resources
                .values()
                .find(|resource| resource.name == name)
                .map(|resource| resource.id)
                .unwrap_or_else(|| panic!("capture holds no {name} resource"))
        };
        let first = resource_named("params-0");
        let second = resource_named("params-1");
        let output = resource_named("probe-output");
        for buffer in [first, second] {
            assert!(
                capture.descriptors.values().any(|descriptor| {
                    matches!(
                        descriptor,
                        md::Descriptor::ConstantBufferView {
                            buffer: Some(id),
                            offset: 0,
                            size: 256,
                        } if *id == buffer
                    )
                }),
                "{mode} capture lacks the constant buffer view for #{}",
                buffer.raw()
            );
        }
        assert!(
            capture
                .descriptor_heaps
                .values()
                .any(|heap| heap.heap_type == 0
                    && heap.num_descriptors == 2
                    && heap.flags & 1 != 0),
            "{mode} capture lacks the shader-visible two-descriptor cbuffer heap"
        );
        for &frame in &frames {
            let commands: Vec<&md::Command> = capture
                .frames
                .get(&frame)
                .expect("captured frame exists")
                .commands()
                .collect();
            let event = commands
                .iter()
                .position(|command| matches!(command, md::Command::Dispatch { x: 1, y: 1, z: 1 }))
                .map(|index| index as u32 + 1)
                .unwrap_or_else(|| panic!("{mode} frame {frame} lacks the dispatch"));
            assert!(
                commands.iter().any(|command| {
                    matches!(
                        command,
                        md::Command::SetComputeRootDescriptorTable {
                            root_parameter: 0,
                            base: md::DescriptorRef { index: 0, .. },
                        }
                    )
                }),
                "{mode} frame {frame} lacks the root descriptor table binding"
            );
            assert!(
                commands.iter().any(|command| {
                    matches!(
                        command,
                        md::Command::SetComputeRootBufferView {
                            root_parameter: 1,
                            kind: md::RootBufferViewKind::UnorderedAccess,
                            resource,
                            offset: 0,
                        } if *resource == output
                    )
                }),
                "{mode} frame {frame} lacks the root UAV binding"
            );
            let content = capture
                .content(frame, output, ContentStage::End)
                .unwrap_or_else(|| panic!("{mode} frame {frame} lacks the output content"));
            assert_eq!(
                f32::from_le_bytes(content[0..4].try_into().unwrap()),
                11.5,
                "{mode} frame {frame} dispatch result"
            );
            let frame_arg = frame.to_string();
            let event_arg = event.to_string();
            let reflection = run_ok(
                &registry,
                &["reflection", &capture_arg],
                "cbuffer array reflection",
            );
            assert!(
                reflection.contains(&format!(
                    "kind=\"uniform buffer\" set=0 binding=0 array={expected_array} name=params size=32"
                )),
                "{mode} reflection lacks the constant buffer array binding:\n{reflection}"
            );
            assert!(
                reflection.contains("path=params.v offset=0 size=16 type=floatx4")
                    && reflection.contains("path=params.n offset=16 size=4 type=uint"),
                "{mode} reflection lacks the constant buffer array layout:\n{reflection}"
            );
            let constants = run_ok(
                &registry,
                &["constants", &capture_arg, &event_arg, "--frame", &frame_arg],
                "cbuffer array constants",
            );
            for (slot, binding, resource, float_value, count_value) in
                [(0, 0, first, "1.5", "10"), (1, 1, second, "2.5", "20")]
            {
                assert!(
                    constants.contains(&format!(
                        "constant stage=compute kind=constantBuffer name=params[{slot}] offset=0 size=32 set=0 binding={binding} resource={}",
                        resource.raw()
                    )),
                    "{mode} constants lack descriptor table slot {slot}:\n{constants}"
                );
                assert!(
                    constants.contains(&format!(
                        "path=params offset=0 type=Params value={{v=({float_value},0,0,0),n={count_value}}}"
                    )),
                    "{mode} constants lack slot {slot} values:\n{constants}"
                );
            }
            assert!(
                !constants.contains("params[2]") && constants.contains("constants 2\n"),
                "{mode} constants decoded past the bound descriptors:\n{constants}"
            );
            let first_value = constants
                .find("value={v=(1.5,0,0,0),n=10}")
                .expect("first slot value");
            let second_value = constants
                .find("value={v=(2.5,0,0,0),n=20}")
                .expect("second slot value");
            assert!(
                first_value < second_value,
                "{mode} constants were not decoded in slot order:\n{constants}"
            );
        }
        let replay = run_ok(
            &registry,
            &[
                "replay",
                &capture_arg,
                "--frame",
                &frames[0].to_string(),
                "--validate",
            ],
            "cbuffer array replay",
        );
        let validation = run_ok(
            &registry,
            &["validate", &capture_arg],
            "cbuffer array validation",
        );
        let summary = run_ok(
            &registry,
            &["summary", &capture_arg],
            "cbuffer array summary",
        );
        assert!(
            validation.contains("contentCapture ") && validation.contains("contentDedup "),
            "{mode} validation lacks content reuse statistics:\n{validation}"
        );
        assert!(
            summary.contains("contentCapture ") && summary.contains("contentDedup "),
            "{mode} summary lacks content reuse statistics:\n{summary}"
        );
        let frame_reuses = capture
            .content_reuses_start
            .iter()
            .filter(|(frame, _)| *frame == frames[0])
            .count();
        let compared_resources: usize = replay
            .lines()
            .find_map(|line| line.strip_prefix("resources "))
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| panic!("{mode} replay lacks resource count:\n{replay}"));
        assert!(
            compared_resources >= frame_reuses,
            "{mode} replay compared {compared_resources} resources, fewer than the {frame_reuses} reused resources:\n{replay}"
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validation errors 0"),
            "{mode} replay is not clean:\n{replay}"
        );
        assert!(
            !replay.contains("compare unproven")
                && !replay.contains("unordered")
                && !replay.contains("logical device has been lost"),
            "{mode} replay left unordered or unproven accesses:\n{replay}"
        );
    }
}
