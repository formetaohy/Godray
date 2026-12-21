#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use lampas_core::ObjectId;
use lampas_frame::{Capture, EventKind, Frame};
use lampas_model::vulkan::{Content, ContentStage, Object};
use lampas_shader::access::{Binding, BindingAccess, BindingClass};
use lampas_shader::access_trace::AddressAccess;
use lampas_shader::reflect::ShaderStage;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-access-hardware-{name}-{}",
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

fn glslang() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("glslangValidator.exe")];
    if let Some(sdk) = std::env::var_os("VULKAN_SDK") {
        candidates.push(PathBuf::from(sdk).join("Bin").join("glslangValidator.exe"));
    }
    for candidate in candidates {
        let status = Command::new(&candidate)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if status.is_ok_and(|status| status.success()) {
            return Some(candidate);
        }
    }
    None
}

fn compile_shader(directory: &Path) -> Result<(), String> {
    let glslang = glslang().ok_or_else(|| "glslangValidator is not installed".to_owned())?;
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("access_probe.comp.glsl");
    let result = Command::new(&glslang)
        .arg("-S")
        .arg("comp")
        .arg(fixture)
        .arg("-o")
        .arg(directory.join("access_comp.spv"))
        .arg("--target-env")
        .arg("vulkan1.3")
        .output()
        .map_err(|error| format!("glslangValidator launch failed: {error}"))?;
    if !result.status.success() {
        return Err(format!("glslangValidator failed: {}", text(&result.stderr)));
    }
    Ok(())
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

fn launch(registry: &Path, name: &str, shaders: &Path) -> Result<Target, String> {
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_access_probe"));
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "vulkan", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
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
            return Err(format!(
                "target {name} never appeared:\n{}",
                output_log(registry, name).unwrap_or_default()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("access probe unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("glslangValidator is not installed")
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

fn descriptor_resource(
    capture: &Capture,
    event: &lampas_frame::Event,
    slot: u32,
    binding: u32,
    array_index: u32,
) -> ObjectId {
    event
        .descriptors(capture)
        .into_iter()
        .find(|descriptor| {
            descriptor.slot == slot
                && descriptor.binding == binding
                && descriptor.array_index == array_index
        })
        .and_then(|descriptor| descriptor.resource)
        .unwrap_or_else(|| {
            panic!(
                "event {} has no descriptor {slot}:{binding}[{array_index}]",
                event.id.raw()
            )
        })
}

fn buffer_word(capture: &Capture, frame: u32, id: ObjectId) -> Option<u32> {
    let content = capture.resource_content(frame, id)?;
    let snapshot = content
        .at(ContentStage::Start)
        .or_else(|| content.at(ContentStage::End))?;
    match &snapshot.content {
        Content::Buffer { data, .. } if data.len() >= 4 => {
            Some(u32::from_le_bytes(data[..4].try_into().unwrap()))
        }
        _ => None,
    }
}

#[test]
fn dynamic_shader_access_traces_descriptor_arrays_and_device_addresses_hardware() {
    let directory = TempDir::new("all");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    if let Err(reason) = compile_shader(directory.path()) {
        if skip(&reason) {
            eprintln!("skipping Vulkan access hardware test: {reason}");
            return;
        }
        panic!("shader compilation failed: {reason}");
    }
    let target = match launch(&registry, "access", directory.path()) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan access hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("access probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("access.lcap");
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
            eprintln!("skipping Vulkan access hardware test: {reason}");
            return;
        }
        panic!("{reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");
    let memory = run_ok(&registry, &["memory", &capture_arg], "memory");
    let memory_header = memory.lines().next().unwrap_or_default();
    let memory_field = |name: &str| {
        memory_header
            .split_whitespace()
            .find_map(|token| token.strip_prefix(&format!("{name}=")))
            .unwrap_or_else(|| panic!("memory header misses {name}:\n{memory}"))
    };
    assert!(memory_header.starts_with("memory frame="), "{memory}");
    assert!(
        memory_field("resources") != "0"
            && memory_field("bytes") != "0B"
            && memory_field("bytes") != "0",
        "memory misses captured resources:\n{memory}"
    );
    assert!(
        memory_field("allocations") != "0"
            && memory_field("occupied") != "0B"
            && memory_field("occupied") != "0",
        "memory misses captured allocations:\n{memory}"
    );
    let sync = run_ok(&registry, &["sync", &capture_arg], "sync");
    assert!(
        sync.lines().any(|line| {
            line.starts_with("op ")
                && line.contains("kind=barrier")
                && line.contains("before=UNDEFINED")
                && line.contains("after=GENERAL")
                && line.contains("source_stage=TOP_OF_PIPE")
                && line.contains("destination_stage=COMPUTE_SHADER")
        }),
        "sync misses the probe image transition:\n{sync}"
    );

    let mut capture = Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    capture
        .attach_content(&capture_path, |frame_id, _, _| frame_id == frame)
        .unwrap();
    let model = Frame::build(&capture, frame).unwrap();
    let dispatches: Vec<&lampas_frame::Event> = model
        .events
        .iter()
        .filter(|event| event.kind == EventKind::Dispatch)
        .collect();
    assert_eq!(dispatches.len(), 2, "probe records two compute dispatches");
    let event_a = dispatches[0];
    let event_b = dispatches[1];
    let event_a_arg = event_a.id.raw().to_string();
    let event_b_arg = event_b.id.raw().to_string();
    let frame_arg = frame.to_string();

    let ssbo: Vec<ObjectId> = (0..3)
        .map(|index| descriptor_resource(&capture, event_a, 0, 0, index))
        .collect();
    let ubo: Vec<ObjectId> = (0..2)
        .map(|index| descriptor_resource(&capture, event_a, 0, 1, index))
        .collect();
    let image: Vec<ObjectId> = (0..2)
        .map(|index| descriptor_resource(&capture, event_a, 0, 2, index))
        .collect();
    let mut address_buffers: Vec<ObjectId> = capture
        .objects
        .iter()
        .filter_map(|entry| match &entry.object {
            Object::Buffer(buffer) if buffer.size == 32 => Some(entry.id),
            _ => None,
        })
        .collect();
    address_buffers.sort();
    assert_eq!(
        address_buffers.len(),
        2,
        "probe owns two device address buffers"
    );
    let (bda_read, bda_write) = match (
        buffer_word(&capture, frame, address_buffers[0]),
        buffer_word(&capture, frame, address_buffers[1]),
    ) {
        (Some(7), Some(0)) => (address_buffers[0], address_buffers[1]),
        (Some(0), Some(7)) => (address_buffers[1], address_buffers[0]),
        other => panic!("device address buffer contents are unexpected: {other:?}"),
    };
    let read_address = *capture
        .buffer_addresses
        .get(&bda_read)
        .expect("device address read buffer address");
    let write_address = *capture
        .buffer_addresses
        .get(&bda_write)
        .expect("device address write buffer address");

    let access_key = Binding::new(BindingClass::UnorderedAccess, 0, 0);
    let constant_key = Binding::new(BindingClass::ConstantBuffer, 0, 1);
    let image_key = Binding::new(BindingClass::UnorderedAccess, 0, 2);
    let read = BindingAccess::from_bools(true, false);
    let write = BindingAccess::from_bools(false, true);

    let probe_a = lampas_replay::access::probe(
        &capture,
        frame,
        event_a.id.raw(),
        true,
        lampas_replay::access::DEFAULT_CAPACITY,
    )
    .unwrap();
    assert_eq!(
        probe_a
            .validation
            .as_ref()
            .map_or(0, lampas_replay::ValidationReport::errors),
        0,
        "instrumented shader raised validation errors: {:#?}",
        probe_a.validation
    );
    let stage_a = probe_a
        .value
        .access
        .stage(ShaderStage::Compute)
        .expect("compute stage access");
    assert!(probe_a.value.access.complete());
    assert_eq!(stage_a.binding_access(access_key, 0), Some(read));
    assert_eq!(stage_a.binding_access(access_key, 1), None);
    assert_eq!(stage_a.binding_access(access_key, 2), Some(write));
    assert_eq!(stage_a.binding_access(constant_key, 0), Some(read));
    assert_eq!(stage_a.binding_access(constant_key, 1), None);
    assert_eq!(stage_a.binding_access(image_key, 0), Some(write));
    assert_eq!(stage_a.binding_access(image_key, 1), None);
    assert!(stage_a.addresses.contains(&AddressAccess {
        address: read_address,
        size: 4,
        access: read,
    }));
    assert!(stage_a.addresses.contains(&AddressAccess {
        address: write_address,
        size: 4,
        access: write,
    }));

    let probe_b = lampas_replay::access::probe(
        &capture,
        frame,
        event_b.id.raw(),
        false,
        lampas_replay::access::DEFAULT_CAPACITY,
    )
    .unwrap();
    let stage_b = probe_b
        .value
        .access
        .stage(ShaderStage::Compute)
        .expect("compute stage access");
    assert_eq!(stage_b.binding_access(access_key, 0), None);
    assert_eq!(stage_b.binding_access(access_key, 1), Some(read));
    assert_eq!(stage_b.binding_access(access_key, 2), Some(write));
    assert_eq!(stage_b.binding_access(constant_key, 0), None);
    assert_eq!(stage_b.binding_access(constant_key, 1), Some(read));
    assert_eq!(stage_b.binding_access(image_key, 0), None);
    assert_eq!(stage_b.binding_access(image_key, 1), Some(write));

    let usage_b = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &ssbo[1].raw().to_string(),
            "--dynamic",
        ],
        "dynamic usage",
    );
    let line_b = usage_b
        .lines()
        .find(|line| line.starts_with(&format!("{event_b_arg} dispatch")))
        .unwrap_or_else(|| panic!("dynamic usage misses the accessed element:\n{usage_b}"));
    assert!(
        line_b.contains(" R ") && line_b.contains("elements=compute:0:0:1=read"),
        "{usage_b}"
    );
    assert!(
        !usage_b
            .lines()
            .any(|line| line.starts_with(&format!("{event_a_arg} dispatch"))),
        "dynamic usage must drop the unexecuted descriptor element:\n{usage_b}"
    );
    let static_usage = run_ok(
        &registry,
        &["usage", &capture_arg, &ssbo[1].raw().to_string()],
        "static usage",
    );
    assert!(
        static_usage
            .lines()
            .any(|line| line.starts_with(&format!("{event_a_arg} dispatch"))),
        "static usage should retain the conservative descriptor array edge:\n{static_usage}"
    );

    let bda_text = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &bda_write.raw().to_string(),
            "--dynamic",
        ],
        "dynamic device address usage",
    );
    assert!(
        bda_text.contains(&format!("{event_a_arg} dispatch W 0+4"))
            && bda_text.contains("ranges=0+4:write"),
        "dynamic usage must report the device address range:\n{bda_text}"
    );

    let constants_a = run_ok(
        &registry,
        &[
            "constants",
            &capture_arg,
            &event_a_arg,
            "--frame",
            &frame_arg,
            "--dynamic",
        ],
        "dynamic constants",
    );
    let constants_lines: Vec<&str> = constants_a
        .lines()
        .filter(|line| line.starts_with("constant "))
        .collect();
    let params0 = constants_lines
        .iter()
        .find(|line| line.contains("name=params[0]"))
        .unwrap_or_else(|| panic!("dynamic constants miss params[0]:\n{constants_a}"));
    let params1 = constants_lines
        .iter()
        .find(|line| line.contains("name=params[1]"))
        .unwrap();
    assert!(
        params0.contains(&format!("resource={}", ubo[0].raw())) && params0.contains("access=read"),
        "{constants_a}"
    );
    assert!(
        params1.contains(&format!("resource={}", ubo[1].raw()))
            && params1.contains("access=unused"),
        "{constants_a}"
    );
    assert!(
        constants_a.contains("element stage=compute set=0 binding=1 element=0 access=read"),
        "{constants_a}"
    );
    assert!(
        !constants_a.contains("element stage=compute set=0 binding=1 element=1"),
        "{constants_a}"
    );

    let history_a = run_ok(
        &registry,
        &[
            "history",
            &capture_arg,
            "0",
            "0",
            "--resource",
            &image[0].raw().to_string(),
            "--frame",
            &frame_arg,
            "--dynamic",
        ],
        "dynamic history",
    );
    assert!(
        history_a
            .lines()
            .any(|line| line.starts_with("mip=") && line.contains("writers=1")),
        "dynamic history misses its single writer:\n{history_a}"
    );
    assert!(
        history_a.lines().any(|line| {
            line.starts_with(&format!("event {event_a_arg} "))
                && line.contains("elements=compute:0:2:0=write")
        }),
        "dynamic history misses the executed writer:\n{history_a}"
    );
    let history_b = run_ok(
        &registry,
        &[
            "history",
            &capture_arg,
            "0",
            "0",
            "--resource",
            &image[1].raw().to_string(),
            "--frame",
            &frame_arg,
            "--dynamic",
        ],
        "dynamic history image 1",
    );
    assert!(
        history_b
            .lines()
            .any(|line| line.starts_with("mip=") && line.contains("writers=1")),
        "dynamic history image 1 misses its single writer:\n{history_b}"
    );
    assert!(
        history_b.lines().any(|line| {
            line.starts_with(&format!("event {event_b_arg} "))
                && line.contains("elements=compute:0:2:1=write")
        }),
        "dynamic history image 1 misses the executed writer:\n{history_b}"
    );
    let static_history = run_ok(
        &registry,
        &[
            "history",
            &capture_arg,
            "0",
            "0",
            "--resource",
            &image[0].raw().to_string(),
            "--frame",
            &frame_arg,
        ],
        "static history",
    );
    assert!(
        static_history
            .lines()
            .any(|line| line.starts_with("mip=") && line.contains("writers=2")),
        "static history keeps both descriptor array candidates:\n{static_history}"
    );

    let flow = run_ok(
        &registry,
        &[
            "flow",
            &capture_arg,
            &event_b_arg,
            "--frame",
            &frame_arg,
            "--dynamic",
        ],
        "dynamic flow",
    );
    assert!(
        flow.lines()
            .any(|line| line.starts_with(&format!("flow frame={frame} event={event_b_arg} "))),
        "{flow}"
    );
    let mut upstream_count = None;
    let mut downstream_resources: Vec<u64> = Vec::new();
    let mut downstream = false;
    for line in flow.lines() {
        if let Some(count) = line.strip_prefix("upstream ") {
            upstream_count = Some(count.trim().parse::<usize>().unwrap());
            downstream = false;
        } else if line.strip_prefix("downstream ").is_some() {
            downstream = true;
        } else if downstream
            && line.starts_with("edge ")
            && let Some(resource) = line
                .split_whitespace()
                .find_map(|token| token.strip_prefix("resource="))
                .and_then(|value| value.parse::<u64>().ok())
        {
            downstream_resources.push(resource);
        }
    }
    assert_eq!(
        upstream_count,
        Some(0),
        "dynamic flow must drop the false descriptor array dependency:\n{flow}"
    );
    for expected in [ssbo[2], bda_write, image[1]] {
        assert!(
            downstream_resources.contains(&expected.raw().into()),
            "dynamic flow misses resource {}:\n{flow}",
            expected.raw()
        );
    }
    for absent in [ssbo[0], ssbo[1], bda_read, image[0], ubo[0], ubo[1]] {
        assert!(
            !downstream_resources.contains(&absent.raw().into()),
            "dynamic flow kept conservative resource {}:\n{flow}",
            absent.raw()
        );
    }
    let target_ssbo = ssbo[2].raw().to_string();
    let read_ssbo = ssbo[0].raw().to_string();
    let decode_word = |label: &str, resource: &str, extra: &[&str]| -> u64 {
        let mut arguments = vec![
            "buffer",
            &capture_arg,
            "--resource",
            resource,
            "--frame",
            &frame_arg,
            "--format",
            "u32",
        ];
        arguments.extend_from_slice(extra);
        let text = run_ok(&registry, &arguments, label);
        let header = text.lines().next().unwrap_or_default();
        assert!(header.contains("layout=uint"), "{label}:\n{text}");
        text.lines()
            .skip_while(|line| !line.starts_with("columns "))
            .nth(1)
            .unwrap_or_else(|| panic!("{label} misses buffer row:\n{text}"))
            .split_whitespace()
            .next_back()
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| panic!("{label} has unparseable buffer row:\n{text}"))
    };
    assert_eq!(
        decode_word("buffer frame start", &target_ssbo, &["--stage", "start"]),
        0
    );
    assert_eq!(
        decode_word("buffer frame end", &target_ssbo, &["--stage", "end"]),
        101
    );
    assert_eq!(
        decode_word(
            "buffer after event a",
            &target_ssbo,
            &["--event", &event_a_arg, "--stage", "end"],
        ),
        31
    );
    assert_eq!(
        decode_word(
            "buffer before event b",
            &target_ssbo,
            &["--event", &event_b_arg, "--stage", "start"],
        ),
        31
    );
    for (label, event) in [
        ("before event a", &event_a_arg),
        ("after event a", &event_a_arg),
        ("before event b", &event_b_arg),
        ("after event b", &event_b_arg),
    ] {
        let stage = if label.starts_with("before") {
            "start"
        } else {
            "end"
        };
        assert_eq!(
            decode_word(
                &format!("read-only buffer {label}"),
                &read_ssbo,
                &["--event", event, "--stage", stage],
            ),
            10
        );
    }

    let reflection = run_ok(&registry, &["reflection", &capture_arg], "reflection");
    let (shader_label, binding_name) = reflection
        .lines()
        .find_map(|line| {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if tokens.first() != Some(&"layout")
                || !tokens.contains(&"binding=0:0")
                || !tokens.contains(&"path=value")
            {
                return None;
            }
            let label = tokens.get(1)?.to_string();
            let binding_line = reflection.lines().find(|candidate| {
                let tokens: Vec<&str> = candidate.split_whitespace().collect();
                tokens.first() == Some(&"binding")
                    && tokens.get(1) == Some(&label.as_str())
                    && tokens.contains(&"set=0")
                    && tokens.contains(&"binding=0")
            })?;
            let name = binding_line
                .split_whitespace()
                .find_map(|token| token.strip_prefix("name="))?
                .trim_matches('"')
                .to_owned();
            Some((label, name))
        })
        .expect("access shader exposes the storage buffer reflection layout");
    let reflected = run_ok(
        &registry,
        &[
            "buffer",
            &capture_arg,
            "--resource",
            &ssbo[0].raw().to_string(),
            "--frame",
            &frame_arg,
            "--stage",
            "start",
            "--shader",
            &shader_label,
            "--binding",
            &binding_name,
        ],
        "reflected buffer",
    );
    let reflected_header = reflected.lines().next().unwrap_or_default();
    assert!(reflected_header.contains("stride=4"), "{reflected}");
    let columns = reflected
        .lines()
        .find(|line| line.starts_with("columns "))
        .unwrap_or_else(|| panic!("reflected buffer misses columns:\n{reflected}"));
    assert!(
        columns.split_whitespace().any(|token| token == "value"),
        "{reflected}"
    );
    let value: u64 = reflected
        .lines()
        .skip_while(|line| !line.starts_with("columns "))
        .nth(1)
        .and_then(|line| line.split_whitespace().next_back())
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("reflected buffer misses its row:\n{reflected}"));
    assert_eq!(value, 10, "{reflected}");
}
