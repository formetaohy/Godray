#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_model::ContentStage;
use lampas_model::vulkan::{Content, Object, ResourceDescriptor};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-descriptor-heap-hardware-{name}-{}",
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
        .args(["launch", "--name", name, "--apis", "vulkan", "--"])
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
    reason.contains("descriptor_heap unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("not running")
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
fn descriptor_heap_capture_reflection_edges_and_replay_hardware() {
    let directory = TempDir::new("full");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_descriptor_heap_probe"));
    let target = match launch(&registry, "descriptor-heap", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan descriptor heap hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("descriptor heap probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("descriptor-heap.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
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
            eprintln!("skipping Vulkan descriptor heap hardware test: {reason}");
            return;
        }
        panic!("descriptor heap capture failed: {reason}");
    }

    let reflection = run_ok(
        &registry,
        &["reflection", &capture_arg],
        "descriptor heap reflection",
    );
    assert!(
        reflection.contains("heap shader:")
            && reflection.contains("heap=resource kind=\"storage buffer\""),
        "reflection did not resolve the untyped resource heap binding:\n{reflection}"
    );
    let calls = run_ok(
        &registry,
        &["events", &capture_arg, "--calls", "--frame", "1"],
        "descriptor heap events",
    );
    assert!(calls.contains("BindResourceHeap(#"), "{calls}");
    assert!(calls.contains("Dispatch(1, 1, 1)"), "{calls}");

    let mut capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    capture
        .attach_content(&capture_path, |frame_id, _, _| frame_id == 1)
        .ok();
    let write = capture
        .host_descriptor_writes
        .iter()
        .find(|write| write.frame_index <= 1 && write.resources.len() == 2)
        .expect("capture holds the semantic two-descriptor heap write");
    assert_eq!(write.ranges.len(), 2, "two descriptor heap ranges");
    let heap_memory = write.ranges[0].memory;
    assert!(
        write
            .ranges
            .iter()
            .all(|range| range.memory == heap_memory && range.size > 0),
        "descriptor heap ranges share the heap buffer memory"
    );
    let mut descriptors = Vec::new();
    for resource in &write.resources {
        let ResourceDescriptor::Buffer {
            buffer,
            offset,
            size,
            ..
        } = resource
        else {
            panic!("descriptor heap write must describe buffers");
        };
        assert_eq!(*offset, 0);
        assert_eq!(*size, 16);
        descriptors.push(*buffer);
    }
    let heap_buffer = capture
        .objects
        .iter()
        .find_map(|entry| match &entry.object {
            Object::Buffer(buffer)
                if buffer.contains_usage(1 << 28) && buffer.memory.memory == Some(heap_memory) =>
            {
                Some(entry.id)
            }
            _ => None,
        })
        .expect("capture holds the descriptor heap buffer");
    for buffer in &descriptors {
        let content = capture
            .resource_content(1, *buffer)
            .and_then(|content| content.at(ContentStage::End))
            .expect("descriptor target end content is captured");
        let Content::Buffer { data, .. } = &content.content else {
            panic!("descriptor target #{} is a buffer", buffer.raw());
        };
        assert_eq!(data.len(), 16);
        assert_eq!(
            u32::from_le_bytes(data[0..4].try_into().unwrap()),
            42,
            "the heap shader must write 42 through target #{}",
            buffer.raw()
        );
    }
    let heap_usage = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &heap_buffer.raw().to_string(),
            "--frame",
            "1",
        ],
        "descriptor heap usage",
    );
    assert!(heap_usage.contains("dispatch R 0+"), "{heap_usage}");
    assert!(
        !heap_usage.contains("host write"),
        "descriptor API writes must not be replayed as raw host writes:\n{heap_usage}"
    );
    for buffer in &descriptors {
        let usage = run_ok(
            &registry,
            &[
                "usage",
                &capture_arg,
                &buffer.raw().to_string(),
                "--frame",
                "1",
            ],
            "descriptor target usage",
        );
        assert!(
            usage.contains("dispatch RW 0+16"),
            "dispatch must read and write descriptor target #{}:\n{usage}",
            buffer.raw()
        );
    }

    let replay = run_ok(
        &registry,
        &["replay", &capture_arg],
        "descriptor heap replay",
    );
    assert!(
        replay.contains("compare identical"),
        "descriptor heap replay is not identical:\n{replay}"
    );
    assert!(
        !replay.contains("logical device has been lost"),
        "descriptor heap replay lost the device:\n{replay}"
    );
}
