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

fn launch_with_env(
    registry: &Path,
    name: &str,
    probe: &Path,
    environment: &[(&str, &str)],
) -> Result<Target, String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lampas"));
    command
        .args(["launch", "--name", name, "--apis", "vulkan", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry);
    for (key, value) in environment {
        command.env(key, value);
    }
    let output = command.output().unwrap();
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

fn launch(registry: &Path, name: &str, probe: &Path) -> Result<Target, String> {
    launch_with_env(registry, name, probe, &[])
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
            && reflection.contains("heap=resource kind=\"storage buffer\"")
            && reflection.contains("heap=resource kind=\"sampled image\"")
            && reflection.contains("heap=sampler kind=sampler"),
        "reflection did not resolve the untyped resource and sampler heap bindings:\n{reflection}"
    );
    assert!(
        reflection.contains("kind=\"uniform buffer\" set=0 binding=0")
            && reflection.contains("kind=\"storage buffer\" set=0 binding=1"),
        "reflection did not resolve the mapped push-data shader bindings:\n{reflection}"
    );
    let calls = run_ok(
        &registry,
        &["events", &capture_arg, "--calls", "--frame", "1"],
        "descriptor heap events",
    );
    assert!(calls.contains("BindResourceHeap(#"), "{calls}");
    assert!(calls.contains("BindSamplerHeap(#"), "{calls}");
    assert!(calls.contains("PushData(0, bank 0, 4 bytes)"), "{calls}");
    assert_eq!(calls.matches("Dispatch(1, 1, 1)").count(), 3, "{calls}");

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

    let image_write = capture
        .host_descriptor_writes
        .iter()
        .find(|write| {
            write.frame_index <= 1
                && write.resources.len() == 3
                && matches!(write.resources[0], ResourceDescriptor::Image { .. })
        })
        .expect("capture holds the image descriptor heap write");
    assert_eq!(image_write.ranges.len(), 3);
    let image_heap_memory = image_write.ranges[0].memory;
    assert!(
        image_write
            .ranges
            .iter()
            .all(|range| range.memory == image_heap_memory),
        "image and buffer descriptors share the resource heap memory"
    );
    assert_ne!(image_heap_memory, heap_memory);
    let ResourceDescriptor::Image {
        image,
        layout,
        usage,
        min_lod,
        ..
    } = &image_write.resources[0]
    else {
        unreachable!("image write starts with an image descriptor");
    };
    assert_eq!(
        *layout,
        ash::vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL.as_raw() as u32
    );
    assert_eq!(
        *usage,
        ash::vk::ImageUsageFlags::SAMPLED.as_raw(),
        "image descriptor heap write must preserve the image view usage pNext"
    );
    if capture.devices.iter().any(|device| {
        device
            .enabled_extensions
            .iter()
            .any(|name| name == "VK_EXT_image_view_min_lod")
    }) {
        assert_eq!(
            *min_lod,
            Some(0.0f32.to_bits()),
            "image descriptor heap write must preserve the image view minLod pNext"
        );
    }
    let image_content = capture
        .resource_content(1, *image)
        .and_then(|content| content.at(ContentStage::End))
        .expect("sampled heap image content is captured");
    let Content::Image { layers, .. } = &image_content.content else {
        panic!("sampled heap descriptor #{} is an image", image.raw());
    };
    assert_eq!(
        layers[0].data,
        [255u8, 128, 0, 255].repeat(4),
        "sampled image keeps its uploaded pixels"
    );
    let mut image_buffers = Vec::new();
    for resource in &image_write.resources[1..] {
        let ResourceDescriptor::Buffer {
            buffer,
            offset,
            size,
            ..
        } = resource
        else {
            panic!("image heap write also describes buffers");
        };
        assert_eq!((*offset, *size), (0, 16));
        image_buffers.push(*buffer);
    }
    let expected_image_buffers = [41u32, 296];
    for (buffer, expected) in image_buffers.iter().zip(expected_image_buffers) {
        let content = capture
            .resource_content(1, *buffer)
            .and_then(|content| content.at(ContentStage::End))
            .expect("image heap buffer end content is captured");
        let Content::Buffer { data, .. } = &content.content else {
            panic!("image heap buffer #{} is a buffer", buffer.raw());
        };
        assert_eq!(
            u32::from_le_bytes(data[0..4].try_into().unwrap()),
            expected,
            "image heap buffer #{} content",
            buffer.raw()
        );
    }
    let mapping_write = capture
        .host_descriptor_writes
        .iter()
        .find(|write| {
            write.frame_index <= 1
                && write.resources.len() == 1
                && matches!(write.resources[0], ResourceDescriptor::Buffer { .. })
        })
        .expect("capture holds the push-data mapping heap write");
    let ResourceDescriptor::Buffer {
        buffer: push_buffer,
        ..
    } = &mapping_write.resources[0]
    else {
        unreachable!("mapping write describes a buffer");
    };
    let push_content = capture
        .resource_content(1, *push_buffer)
        .and_then(|content| content.at(ContentStage::End))
        .expect("push data output end content is captured");
    let Content::Buffer { data, .. } = &push_content.content else {
        panic!("push data descriptor target is a buffer");
    };
    assert_eq!(u32::from_le_bytes(data[0..4].try_into().unwrap()), 78);

    let sampler_write = capture
        .host_descriptor_writes
        .iter()
        .find(|write| write.frame_index <= 1 && write.samplers.len() == 2)
        .expect("capture holds the two-sampler heap write");
    assert!(sampler_write.resources.is_empty());
    assert_eq!(sampler_write.ranges.len(), 2);
    let sampler_memory = sampler_write.ranges[0].memory;
    assert!(
        sampler_write
            .ranges
            .iter()
            .all(|range| range.memory == sampler_memory && range.size > 0),
        "sampler heap ranges share memory"
    );
    assert_eq!(sampler_write.samplers[0].mag_filter, 0);
    assert_eq!(sampler_write.samplers[0].min_filter, 0);
    assert_eq!(sampler_write.samplers[1].mag_filter, 1);
    assert_eq!(sampler_write.samplers[1].min_filter, 1);

    let heap_buffer_of = |memory| {
        capture
            .objects
            .iter()
            .find_map(|entry| match &entry.object {
                Object::Buffer(buffer)
                    if buffer.contains_usage(1 << 28) && buffer.memory.memory == Some(memory) =>
                {
                    Some(entry.id)
                }
                _ => None,
            })
            .expect("capture holds the descriptor heap buffer")
    };
    let image_heap_buffer = heap_buffer_of(image_heap_memory);
    let sampler_heap_buffer = heap_buffer_of(sampler_memory);
    let mapping_heap_buffer = heap_buffer_of(mapping_write.ranges[0].memory);
    for (buffer, label) in [
        (image_heap_buffer, "image resource heap"),
        (mapping_heap_buffer, "mapping resource heap"),
        (sampler_heap_buffer, "sampler heap"),
    ] {
        let usage = run_ok(
            &registry,
            &[
                "usage",
                &capture_arg,
                &buffer.raw().to_string(),
                "--frame",
                "1",
            ],
            label,
        );
        assert!(
            usage.contains("dispatch R 0+"),
            "{label} must be read by the mapped shader:\n{usage}"
        );
        assert!(
            !usage.contains("host write"),
            "descriptor API writes must not appear as raw host writes:\n{usage}"
        );
    }
    let image_usage = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &image.raw().to_string(),
            "--frame",
            "1",
        ],
        "sampled heap image usage",
    );
    assert!(image_usage.contains("dispatch R"), "{image_usage}");
    for buffer in &image_buffers {
        let usage = run_ok(
            &registry,
            &[
                "usage",
                &capture_arg,
                &buffer.raw().to_string(),
                "--frame",
                "1",
            ],
            "image heap buffer usage",
        );
        assert!(usage.contains("dispatch RW 0+16"), "{usage}");
    }
    let push_usage = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &push_buffer.raw().to_string(),
            "--frame",
            "1",
        ],
        "push data output usage",
    );
    assert!(push_usage.contains("dispatch RW 0+16"), "{push_usage}");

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
    assert!(
        !replay.contains("compare unproven") && !replay.contains("unordered"),
        "descriptor heap replay left unordered accesses:\n{replay}"
    );
}

#[test]
fn descriptor_heap_rejects_unsupported_descriptor_hardware() {
    let directory = TempDir::new("unsupported");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_descriptor_heap_probe"));
    let target = match launch_with_env(
        &registry,
        "descriptor-heap-unsupported",
        &probe,
        &[("LAMPAS_PROBE_UNSUPPORTED", "1")],
    ) {
        Ok(target) => target,
        Err(reason) if skip(&reason) || reason.contains("unsupported descriptor type write") => {
            eprintln!("skipping Vulkan descriptor heap rejection test: {reason}");
            return;
        }
        Err(reason) => panic!("descriptor heap unsupported probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("unsupported.lcap");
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
            eprintln!("skipping Vulkan descriptor heap rejection test: {reason}");
            return;
        }
        panic!("unsupported descriptor capture failed: {reason}");
    }
    let validation = run_ok(
        &registry,
        &["validate", &capture_arg],
        "unsupported descriptor validation",
    );
    assert!(
        validation.contains("blocker \"the captured program used vkWriteResourceDescriptorsEXT")
            && validation.contains(
                "descriptor type 1000165000 (ACCELERATION_STRUCTURE_NV) is not supported"
            ),
        "unsupported descriptor write must mark the capture unsupported with its type:\n{validation}"
    );
    let replay = lampas(&registry, &["replay", &capture_arg]);
    assert!(
        !replay.status.success(),
        "unsupported descriptor capture replayed successfully"
    );
    let stderr = text(&replay.stderr);
    assert!(
        stderr.contains("descriptor heap contents lampas cannot reconstruct"),
        "unsupported descriptor replay did not explain its rejection:\n{stderr}"
    );
}
