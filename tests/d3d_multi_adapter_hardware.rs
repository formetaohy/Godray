#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_model::ContentStage;
use lampas_model::direct3d as md;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FENCE_FLAG_SHARED, D3D12_FENCE_FLAG_SHARED_CROSS_ADAPTER, D3D12_HEAP_FLAG_SHARED,
    D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER, D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
    D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-multi-adapter-hardware-{name}-{}",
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
    let path = registry.join(name).join("output.log");
    std::fs::read_to_string(path).ok()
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
    reason.contains("adapter:")
        || reason.contains("probe error:")
        || reason.contains("device:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
}

fn capture(registry: &Path, name: &str, out: &Path) -> Result<(), String> {
    let out = out.to_string_lossy().into_owned();
    let output = lampas(
        registry,
        &[
            "capture",
            "--target",
            name,
            "--frames",
            "2",
            "--timeout",
            "30",
            "--out",
            &out,
        ],
    );
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "capture failed:\nstdout:{}\nstderr:{}",
        text(&output.stdout),
        text(&output.stderr)
    ))
}

fn log_luid(log: &str, label: &str) -> Option<u64> {
    let prefix = format!("{label} adapter luid ");
    log.lines().find_map(|line| {
        let value = line.strip_prefix(&prefix)?;
        u64::from_str_radix(value.trim().trim_start_matches("0x"), 16).ok()
    })
}

#[test]
fn multi_adapter_capture_and_replay_hardware() {
    let directory = TempDir::new("presenting");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_multi_adapter_probe"));
    let target = match launch(&registry, "multi-adapter", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 multi-adapter hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("multi-adapter launch failed: {reason}"),
    };
    let capture_path = directory.path().join("multi-adapter.lcap");
    if let Err(reason) = capture(&registry, &target.name, &capture_path) {
        if skip(&reason) {
            eprintln!("skipping Direct3D 12 multi-adapter hardware test: {reason}");
            return;
        }
        panic!("multi-adapter capture failed: {reason}");
    }
    let log = output_log(&registry, &target.name)
        .unwrap_or_else(|| panic!("probe log is missing for {}", target.name));
    let producer_luid = log_luid(&log, "producer")
        .unwrap_or_else(|| panic!("probe log lacks producer adapter luid:\n{log}"));
    let presenter_luid = log_luid(&log, "presenter")
        .unwrap_or_else(|| panic!("probe log lacks presenter adapter luid:\n{log}"));
    assert_ne!(
        producer_luid, presenter_luid,
        "the probe must capture devices on two different adapters"
    );

    let loaded =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("capture load failed: {error}"));
    assert_eq!(
        loaded.device.as_ref().map(|device| device.adapter_luid),
        Some(presenter_luid),
        "capture device adapter must migrate to the presenting device"
    );
    assert!(
        loaded
            .warnings
            .iter()
            .any(|warning| warning.contains("devices were created on different adapters")),
        "capture must record the multi-adapter warning: {:?}",
        loaded.warnings
    );
    assert!(
        loaded.frames.len() >= 2,
        "capture must hold two frames, got {}",
        loaded.frames.len()
    );
    let shared_heap_flags =
        (D3D12_HEAP_FLAG_SHARED.0 | D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER.0) as u32;
    let (shared_heap, _) = loaded
        .heaps
        .iter()
        .find(|(_, heap)| heap.flags & shared_heap_flags == shared_heap_flags)
        .expect("capture must hold the cross-adapter shared heap");
    let allow_cross_adapter = D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER.0 as u32;
    let placed: Vec<_> = loaded
        .resources
        .values()
        .filter(|resource| {
            matches!(
                resource.resource.placement,
                md::ResourcePlacement::Placed { heap, offset: 0 } if heap == *shared_heap
            ) && resource.resource.flags & allow_cross_adapter != 0
        })
        .collect();
    assert_eq!(
        placed.len(),
        2,
        "capture must hold one placed resource per adapter on the shared heap"
    );
    let mut placed_pattern = vec![0u8; 4096];
    for row in 0..16usize {
        for column in 0..16usize {
            let offset = row * 256 + column * 4;
            placed_pattern[offset..offset + 4].copy_from_slice(&[32, 160, 64, 255]);
        }
    }
    let mut placed_contents = 0usize;
    for resource in &placed {
        if let Some(bytes) = loaded.contents.iter().find_map(|((_, id, stage), bytes)| {
            (*id == resource.id && *stage == ContentStage::End).then_some(bytes)
        }) {
            assert_eq!(bytes, &placed_pattern, "placed shared heap buffer content");
            placed_contents += 1;
        }
    }
    assert!(
        placed_contents >= 1,
        "capture must hold the placed shared heap buffer content"
    );
    assert!(
        loaded.resources.values().any(|resource| {
            matches!(
                &resource.resource.kind,
                md::ResourceKind::Texture(texture)
                    if texture.layout == D3D12_TEXTURE_LAYOUT_ROW_MAJOR.0 as u32
            ) && resource.resource.flags & allow_cross_adapter != 0
        }),
        "capture must hold the ROW_MAJOR cross-adapter shared texture"
    );
    assert!(
        loaded
            .warnings
            .iter()
            .any(|warning| warning.contains("opened external shared resource")),
        "capture must record the exterior shared texture open: {:?}",
        loaded.warnings
    );
    let fence_flags = (D3D12_FENCE_FLAG_SHARED.0 | D3D12_FENCE_FLAG_SHARED_CROSS_ADAPTER.0) as u32;
    let shared_fence = loaded
        .fences
        .iter()
        .find(|(_, fence)| fence.flags & fence_flags == fence_flags)
        .map(|(id, _)| *id)
        .expect("capture must hold the cross-adapter shared fence");
    for frame in loaded.frames.values() {
        let signaled = frame.submissions.iter().any(|submission| {
            matches!(
                submission,
                md::Submission::Signal { fence, .. } if *fence == shared_fence
            )
        });
        let waited = frame.submissions.iter().any(|submission| {
            matches!(
                submission,
                md::Submission::Wait { fence, .. } if *fence == shared_fence
            )
        });
        assert!(
            signaled && waited,
            "frame must record cross-adapter fence signal and wait"
        );
        assert!(
            frame.commands().any(|command| matches!(
                command,
                md::Command::CopyBufferRegion {
                    destination,
                    size: 4096,
                    ..
                } if placed.iter().any(|resource| resource.id == *destination)
            )),
            "frame must copy into the placed shared heap buffer"
        );
    }

    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(&registry, &["replay", &capture_arg, "--validate"]);
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(
        output.status.success(),
        "multi-adapter replay failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains("compare identical"),
        "multi-adapter replay did not compare identical:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains("validation errors 0"),
        "multi-adapter replay raised validation errors:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains("recreated locally without cross-adapter sharing flags"),
        "multi-adapter replay did not report local resource recreation:\nstdout:{stdout}\nstderr:{stderr}"
    );
}
