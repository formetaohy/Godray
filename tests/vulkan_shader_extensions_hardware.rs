#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0600, 0, 200, 0];

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-shader-extensions-hardware-{name}-{}",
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

fn inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
    words.extend_from_slice(operands);
    words
}

fn pack_name(name: &str) -> Vec<u32> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn shader_module() -> Vec<u32> {
    const OP_NAME: u32 = 5;
    const OP_EXTENSION: u32 = 10;
    const OP_MEMORY_MODEL: u32 = 14;
    const OP_ENTRY_POINT: u32 = 15;
    const OP_EXECUTION_MODE: u32 = 16;
    const OP_CAPABILITY: u32 = 17;
    const OP_TYPE_VOID: u32 = 19;
    const OP_TYPE_INT: u32 = 21;
    const OP_TYPE_ARRAY: u32 = 28;
    const OP_TYPE_STRUCT: u32 = 30;
    const OP_TYPE_POINTER: u32 = 32;
    const OP_TYPE_FUNCTION: u32 = 33;
    const OP_CONSTANT: u32 = 43;
    const OP_FUNCTION: u32 = 54;
    const OP_FUNCTION_END: u32 = 56;
    const OP_VARIABLE: u32 = 59;
    const OP_LOAD: u32 = 61;
    const OP_STORE: u32 = 62;
    const OP_ACCESS_CHAIN: u32 = 65;
    const OP_DECORATE: u32 = 71;
    const OP_MEMBER_DECORATE: u32 = 72;
    const OP_LABEL: u32 = 248;
    const OP_RETURN: u32 = 253;
    const OP_CONSTANT_DATA: u32 = 5147;
    const OP_SPEC_CONSTANT_DATA: u32 = 5148;
    const OP_ARRIVE: u32 = 6142;
    const OP_WAIT: u32 = 6143;
    const DECORATION_SPEC_ID: u32 = 1;
    const DECORATION_BLOCK: u32 = 2;
    const DECORATION_BINDING: u32 = 33;
    const DECORATION_DESCRIPTOR_SET: u32 = 34;
    const DECORATION_OFFSET: u32 = 35;
    const DECORATION_UTF_ENCODED_KHR: u32 = 5145;
    const STORAGE_CLASS_WORKGROUP: u32 = 4;
    const STORAGE_CLASS_STORAGE_BUFFER: u32 = 12;
    let mut words = HEADER.to_vec();
    words.extend(inst(OP_CAPABILITY, &[1]));
    words.extend(inst(OP_CAPABILITY, &[6141]));
    words.extend(inst(OP_CAPABILITY, &[5146]));
    for name in ["SPV_EXT_split_barrier", "SPV_KHR_constant_data"] {
        let operands = pack_name(name);
        words.extend(inst(OP_EXTENSION, &operands));
    }
    words.extend(inst(OP_MEMORY_MODEL, &[0, 1]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[41, 42]);
    words.extend(inst(OP_ENTRY_POINT, &entry));
    words.extend(inst(OP_EXECUTION_MODE, &[1, 17, 4, 1, 1]));
    words.extend(inst(OP_DECORATE, &[8, DECORATION_UTF_ENCODED_KHR]));
    words.extend(inst(OP_DECORATE, &[15, DECORATION_UTF_ENCODED_KHR]));
    words.extend(inst(OP_DECORATE, &[14, DECORATION_SPEC_ID, 0]));
    words.extend(inst(OP_DECORATE, &[40, DECORATION_BLOCK]));
    words.extend(inst(OP_MEMBER_DECORATE, &[40, 0, DECORATION_OFFSET, 0]));
    words.extend(inst(OP_DECORATE, &[41, DECORATION_DESCRIPTOR_SET, 0]));
    words.extend(inst(OP_DECORATE, &[41, DECORATION_BINDING, 0]));
    let mut name = vec![10];
    name.extend(pack_name("greeting"));
    words.extend(inst(OP_NAME, &name));
    words.extend(inst(OP_TYPE_VOID, &[2]));
    words.extend(inst(OP_TYPE_INT, &[4, 32, 0]));
    words.extend(inst(OP_TYPE_INT, &[5, 8, 0]));
    words.extend(inst(OP_CONSTANT, &[4, 6, 6]));
    words.extend(inst(OP_CONSTANT, &[4, 7, 2]));
    words.extend(inst(OP_CONSTANT, &[4, 9, 0]));
    words.extend(inst(OP_CONSTANT, &[4, 12, 2]));
    words.extend(inst(OP_CONSTANT, &[4, 13, 0x108]));
    words.extend(inst(OP_TYPE_ARRAY, &[8, 5, 6]));
    words.extend(inst(OP_TYPE_ARRAY, &[15, 5, 7]));
    words.extend(inst(OP_CONSTANT_DATA, &[8, 10, 0x6c6c_6568, 0x0000_006f]));
    words.extend(inst(OP_SPEC_CONSTANT_DATA, &[15, 14, 0x0000_7525]));
    words.extend(inst(OP_TYPE_STRUCT, &[40, 4]));
    words.extend(inst(
        OP_TYPE_POINTER,
        &[29, STORAGE_CLASS_STORAGE_BUFFER, 4],
    ));
    words.extend(inst(
        OP_TYPE_POINTER,
        &[30, STORAGE_CLASS_STORAGE_BUFFER, 40],
    ));
    words.extend(inst(OP_TYPE_POINTER, &[31, STORAGE_CLASS_WORKGROUP, 4]));
    words.extend(inst(OP_TYPE_FUNCTION, &[3, 2]));
    words.extend(inst(OP_VARIABLE, &[30, 41, STORAGE_CLASS_STORAGE_BUFFER]));
    words.extend(inst(OP_VARIABLE, &[31, 42, STORAGE_CLASS_WORKGROUP]));
    words.extend(inst(OP_FUNCTION, &[2, 1, 0, 3]));
    words.extend(inst(OP_LABEL, &[50]));
    words.extend(inst(OP_ACCESS_CHAIN, &[29, 43, 41, 9]));
    words.extend(inst(OP_LOAD, &[4, 44, 43]));
    words.extend(inst(OP_STORE, &[43, 44]));
    words.extend(inst(OP_STORE, &[42, 44]));
    words.extend(inst(OP_ARRIVE, &[12, 12, 13]));
    words.extend(inst(OP_WAIT, &[12, 12, 13]));
    words.extend(inst(OP_LOAD, &[4, 45, 42]));
    words.extend(inst(OP_STORE, &[43, 45]));
    words.extend(inst(OP_RETURN, &[]));
    words.extend(inst(OP_FUNCTION_END, &[]));
    words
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
    launch_env(registry, name, shaders, &[])
}

fn launch_env(
    registry: &Path,
    name: &str,
    shaders: &Path,
    environment: &[(&str, &str)],
) -> Result<Target, String> {
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_trace_probe"));
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "vulkan", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER_DIR", shaders)
        .envs(environment.iter().copied())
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
            panic!("target {name} never appeared in the registry");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("trace unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("vkCreateWin32SurfaceKHR")
        || reason.contains("surface formats")
        || reason.contains("surface capabilities")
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
fn vulkan_shader_extensions_reflect_and_trace_hardware() {
    let directory = TempDir::new("probe");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&shaders).unwrap();
    let words = shader_module();
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    std::fs::write(shaders.join("workgroup_trace.comp.spv"), bytes).unwrap();
    let target = match launch(&registry, "extensions-probe", &shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan shader extensions hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("trace probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("extensions.lcap");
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
            eprintln!("skipping Vulkan shader extensions hardware test: {reason}");
            return;
        }
        panic!("shader extensions capture failed: {reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");
    let reflection = run_ok(
        &registry,
        &["reflection", &capture_arg],
        "shader extension reflection",
    );
    let feature_label = reflection
        .lines()
        .find_map(|line| {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            (tokens.first() == Some(&"feature") && tokens.get(2) == Some(&"name=SplitBarrierEXT"))
                .then(|| tokens.get(1).map(|label| (*label).to_owned()))
                .flatten()
        })
        .unwrap_or_else(|| panic!("capture holds no SplitBarrierEXT feature:\n{reflection}"));
    assert!(
        reflection.lines().any(|line| {
            line.starts_with(&format!("feature {feature_label} "))
                && line.contains("name=ConstantDataKHR")
        }),
        "{reflection}"
    );
    assert!(
        reflection.lines().any(|line| {
            line.starts_with(&format!("constantData {feature_label} "))
                && line.contains("utf8=1")
                && line.contains("text=hello")
        }),
        "capture holds no UTF-8 constant data:\n{reflection}"
    );

    let replay = run_ok(
        &registry,
        &["replay", &capture_arg],
        "shader extensions replay",
    );
    assert!(replay.contains("compare identical"), "{replay}");

    let capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let model = lampas_frame::Frame::build(&capture, frame).unwrap();
    let event = model
        .events
        .iter()
        .find(|event| event.kind == lampas_frame::EventKind::Dispatch)
        .map(|event| event.id.raw())
        .expect("capture holds the compute dispatch");
    let trace_path = registry.join("split-barrier-trace.json");
    let trace_arg = trace_path.to_string_lossy().into_owned();
    let trace_note = run_ok(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event.to_string(),
            "--frame",
            &frame.to_string(),
            "--stage",
            "compute",
            "--workgroup",
            "0",
            "0",
            "0",
            "--out",
            &trace_arg,
        ],
        "split barrier workgroup trace export",
    );
    assert!(trace_note.contains("wrote "), "{trace_note}");
    let trace_json = std::fs::read_to_string(&trace_path).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&trace_json).unwrap();
    assert_eq!(parsed["simulation"]["consistent"], true, "{trace_json}");
    let invocations: Vec<u64> = parsed["simulation"]["invocations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_u64().unwrap())
        .collect();
    assert_eq!(invocations, vec![0, 1, 2, 3], "{trace_json}");
    let phases = parsed["simulation"]["phases"].as_array().unwrap();
    assert_eq!(phases.len(), 3, "{trace_json}");
    let records = parsed["records"].as_array().unwrap();
    let mut arrive = 0usize;
    let mut wait = 0usize;
    for record in records {
        if record["barrier"] == "arrive" {
            arrive += 1;
        }
        if record["barrier"] == "wait" {
            wait += 1;
        }
    }
    assert_eq!(arrive, 4, "{trace_json}");
    assert_eq!(wait, 4, "{trace_json}");
}

fn shader_abort_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    for capability in [1u32, 5120, 5146] {
        words.extend(inst(17, &[capability]));
    }
    for name in ["SPV_KHR_abort", "SPV_KHR_constant_data"] {
        let operands = pack_name(name);
        words.extend(inst(10, &operands));
    }
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 17, 1, 1, 1]));
    words.extend(inst(71, &[8, 5145]));
    words.extend(inst(19, &[2]));
    words.extend(inst(33, &[3, 2]));
    words.extend(inst(21, &[4, 32, 0]));
    words.extend(inst(21, &[5, 8, 0]));
    words.extend(inst(43, &[4, 6, 6]));
    words.extend(inst(28, &[8, 5, 6]));
    words.extend(inst(5147, &[8, 9, 0x726f_6261, 0x0000_0074]));
    words.extend(inst(30, &[10, 8]));
    words.extend(inst(44, &[10, 11, 9]));
    words.extend(inst(54, &[2, 1, 0, 3]));
    words.extend(inst(248, &[20]));
    words.extend(inst(5121, &[10, 11]));
    words.extend(inst(56, &[]));
    words
}

#[test]
fn vulkan_shader_abort_message_reports_fault_hardware() {
    let directory = TempDir::new("abort");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&shaders).unwrap();
    let words = shader_abort_module();
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    std::fs::write(shaders.join("shader_abort.comp.spv"), bytes).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_shader_abort_probe"));
    let name = "shader-abort-probe";
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "vulkan", "--"])
        .arg(&probe)
        .env("LAMPAS_TARGET_DIR", &registry)
        .env("LAMPAS_PROBE_SHADER_DIR", &shaders)
        .output()
        .unwrap();
    if !output.status.success() {
        let reason = format!(
            "launch failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        );
        if skip(&reason) {
            eprintln!("skipping Vulkan shader abort hardware test: {reason}");
            return;
        }
        panic!("shader abort probe launch failed: {reason}");
    }
    let target = Target {
        registry: registry.clone(),
        name: name.to_owned(),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let output = lampas(&registry, &["targets"]);
        if text(&output.stdout).contains(name) {
            break;
        }
        if let Some(log) = output_log(&registry, name)
            && let Some(line) = log.lines().find(|line| line.contains("probe error:"))
        {
            if skip(line) {
                eprintln!("skipping Vulkan shader abort hardware test: {line}");
                return;
            }
            panic!("shader abort probe failed: {line}");
        }
        if Instant::now() >= deadline {
            panic!("target {name} never appeared in the registry");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let capture_path = directory.path().join("shader-abort.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &[
            "capture",
            "--target",
            name,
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
            eprintln!("skipping Vulkan shader abort hardware test: {reason}");
            return;
        }
        panic!("shader abort capture failed: {reason}");
    }
    drop(target);
    let capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    assert!(
        !capture.device_faults.is_empty(),
        "shader abort capture holds no device fault"
    );
    let report = run_ok(&registry, &["fault", &capture_arg], "shader abort fault");
    assert!(report.starts_with("faults "), "{report}");
    let mut formatted = Vec::new();
    for event in &capture.device_faults {
        for message in lampas_shader::abort::messages(&event.abort_message) {
            formatted.push(lampas_shader::abort::format(message));
        }
    }
    if !formatted.is_empty() {
        assert!(
            formatted.iter().any(|message| message.contains("abort")),
            "{formatted:?}"
        );
        assert!(
            report.contains("abort-message=") && report.contains("abort"),
            "{report}"
        );
    }
}

fn spirv_types_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    for capability in [
        1u32, 5116, 4212, 4228, 4229, 4230, 4231, 4232, 6024, 6030, 5426, 5414,
    ] {
        words.extend(inst(17, &[capability]));
    }
    for name in [
        "SPV_KHR_bfloat16",
        "SPV_EXT_float8",
        "SPV_EXT_ocp_microscaling_types",
        "SPV_EXT_replicated_composites",
        "SPV_KHR_fma",
        "SPV_EXT_shader_64bit_indexing",
        "SPV_NV_raw_access_chains",
    ] {
        let operands = pack_name(name);
        words.extend(inst(10, &operands));
    }
    words.extend(inst(14, &[0, 1]));
    let mut entry = vec![5u32, 1];
    entry.extend(pack_name("main"));
    entry.push(30);
    words.extend(inst(15, &entry));
    words.extend(inst(16, &[1, 17, 1, 1, 1]));
    words.extend(inst(16, &[1, 5427]));
    words.extend(inst(71, &[16, 6, 4]));
    words.extend(inst(71, &[17, 2]));
    words.extend(inst(72, &[17, 0, 35, 0]));
    words.extend(inst(71, &[30, 34, 0]));
    words.extend(inst(71, &[30, 33, 0]));
    words.extend(inst(19, &[2]));
    words.extend(inst(33, &[3, 2]));
    words.extend(inst(21, &[4, 32, 0]));
    words.extend(inst(21, &[5, 64, 0]));
    words.extend(inst(22, &[6, 32]));
    words.extend(inst(23, &[7, 6, 4]));
    words.extend(inst(22, &[8, 16, 0]));
    words.extend(inst(22, &[9, 8, 4214]));
    words.extend(inst(22, &[10, 8, 4215]));
    words.extend(inst(22, &[11, 6, 4223]));
    words.extend(inst(22, &[12, 6, 4224]));
    words.extend(inst(22, &[13, 4, 4225]));
    words.extend(inst(22, &[14, 8, 4226]));
    words.extend(inst(22, &[15, 8, 4227]));
    words.extend(inst(29, &[16, 4]));
    words.extend(inst(30, &[17, 16]));
    words.extend(inst(32, &[18, 12, 17]));
    words.extend(inst(32, &[19, 12, 4]));
    for (id, value) in [
        (20u32, 0u32),
        (21, 1),
        (22, 4),
        (23, 2),
        (29, 3),
        (31, 4),
        (32, 5),
        (33, 6),
        (34, 7),
        (35, 8),
    ] {
        words.extend(inst(43, &[4, id, value]));
    }
    words.extend(inst(43, &[5, 28, 0, 0]));
    words.extend(inst(43, &[6, 25, 0x3f80_0000]));
    words.extend(inst(43, &[6, 26, 0x4000_0000]));
    words.extend(inst(43, &[6, 27, 0x4040_0000]));
    words.extend(inst(4461, &[7, 62, 25]));
    words.extend(inst(59, &[18, 30, 12]));
    words.extend(inst(54, &[2, 1, 0, 3]));
    words.extend(inst(248, &[40]));
    words.extend(inst(115, &[8, 50, 25]));
    words.extend(inst(115, &[6, 51, 50]));
    words.extend(inst(124, &[4, 52, 51]));
    words.extend(inst(115, &[9, 53, 25]));
    words.extend(inst(115, &[10, 54, 25]));
    words.extend(inst(115, &[6, 55, 53]));
    words.extend(inst(115, &[6, 56, 54]));
    words.extend(inst(124, &[4, 57, 55]));
    words.extend(inst(124, &[4, 58, 56]));
    words.extend(inst(4427, &[6, 60, 25, 26, 27]));
    words.extend(inst(124, &[4, 61, 60]));
    words.extend(inst(4463, &[7, 63, 26]));
    words.extend(inst(81, &[6, 64, 62, 0]));
    words.extend(inst(81, &[6, 65, 63, 1]));
    words.extend(inst(124, &[4, 66, 64]));
    words.extend(inst(124, &[4, 67, 65]));
    words.extend(inst(68, &[5, 68, 30, 0]));
    words.extend(inst(113, &[4, 69, 68]));
    words.extend(inst(65, &[19, 70, 30, 20, 28]));
    words.extend(inst(65, &[19, 72, 30, 20, 20]));
    words.extend(inst(62, &[72, 52]));
    words.extend(inst(65, &[19, 73, 30, 20, 21]));
    words.extend(inst(62, &[73, 57]));
    words.extend(inst(65, &[19, 74, 30, 20, 23]));
    words.extend(inst(62, &[74, 58]));
    words.extend(inst(65, &[19, 75, 30, 20, 29]));
    words.extend(inst(62, &[75, 61]));
    words.extend(inst(65, &[19, 76, 30, 20, 31]));
    words.extend(inst(62, &[76, 66]));
    words.extend(inst(65, &[19, 77, 30, 20, 32]));
    words.extend(inst(62, &[77, 67]));
    words.extend(inst(65, &[19, 78, 30, 20, 33]));
    words.extend(inst(62, &[78, 69]));
    words.extend(inst(61, &[4, 79, 70]));
    words.extend(inst(65, &[19, 80, 30, 20, 34]));
    words.extend(inst(62, &[80, 79]));
    words.extend(inst(5398, &[19, 81, 30, 22, 21, 20]));
    words.extend(inst(61, &[4, 82, 81]));
    words.extend(inst(65, &[19, 83, 30, 20, 35]));
    words.extend(inst(62, &[83, 82]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
    words
}

#[test]
fn vulkan_spirv_types_and_extensions_reflect_trace_and_replay_hardware() {
    let directory = TempDir::new("spirv-types");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&shaders).unwrap();
    let words = spirv_types_module();
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    std::fs::write(shaders.join("spirv_types.comp.spv"), bytes).unwrap();
    let target = match launch_env(
        &registry,
        "spirv-types-probe",
        &shaders,
        &[
            ("LAMPAS_PROBE_MODE", "spirv-types"),
            ("LAMPAS_PROBE_SHADER", "spirv_types.comp.spv"),
        ],
    ) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan SPIR-V types hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("SPIR-V types probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("spirv-types.lcap");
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
            eprintln!("skipping Vulkan SPIR-V types hardware test: {reason}");
            return;
        }
        panic!("SPIR-V types capture failed: {reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");
    let reflection = run_ok(
        &registry,
        &["reflection", &capture_arg],
        "SPIR-V types reflection",
    );
    let feature_labels: Vec<String> = reflection
        .lines()
        .filter_map(|line| {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            (tokens.first() == Some(&"feature"))
                .then(|| tokens.get(1).map(|label| (*label).to_owned()))
                .flatten()
        })
        .collect();
    let features = [
        "BFloat16TypeKHR",
        "Float8EXT",
        "Float4EXT",
        "Float6EXT",
        "Float8UnsignedE8M0EXT",
        "MXInt8EXT",
        "BitcastExtractEXT",
        "ReplicatedCompositesEXT",
        "FMAKHR",
        "Shader64BitIndexingEXT",
        "RawAccessChainsNV",
    ];
    let components = [
        "bfloat16",
        "float8_e4m3",
        "float8_e5m2",
        "float6_e2m3",
        "float6_e3m2",
        "float4_e2m1",
        "float8_e8m0",
        "mxint8",
    ];
    let typed_label = feature_labels
        .iter()
        .find(|label| {
            features.iter().all(|feature| {
                reflection.lines().any(|line| {
                    line.starts_with(&format!("feature {label} "))
                        && line.contains(&format!("name={feature}"))
                })
            }) && components.iter().all(|component| {
                reflection.lines().any(|line| {
                    line.starts_with(&format!("type {label} "))
                        && line.contains(&format!("component={component}"))
                })
            })
        })
        .unwrap_or_else(|| panic!("capture holds no typed shader:\n{reflection}"));
    assert!(!typed_label.is_empty());

    let replay = run_ok(&registry, &["replay", &capture_arg], "SPIR-V types replay");
    assert!(replay.contains("compare identical"), "{replay}");
    let capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let model = lampas_frame::Frame::build(&capture, frame).unwrap();
    let event = model
        .events
        .iter()
        .find(|event| event.kind == lampas_frame::EventKind::Dispatch)
        .map(|event| event.id.raw())
        .expect("capture holds the compute dispatch");
    let trace_path = registry.join("types-trace.json");
    let trace_arg = trace_path.to_string_lossy().into_owned();
    let trace_note = run_ok(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event.to_string(),
            "--frame",
            &frame.to_string(),
            "--stage",
            "compute",
            "--invocation",
            "0",
            "0",
            "0",
            "--out",
            &trace_arg,
        ],
        "SPIR-V types trace export",
    );
    assert!(trace_note.contains("wrote "), "{trace_note}");
    let trace = std::fs::read_to_string(&trace_path).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&trace).unwrap();
    assert!(
        parsed["records"]
            .as_array()
            .is_some_and(|records| !records.is_empty()),
        "{trace}"
    );
}
