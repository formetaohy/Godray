#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_core::ObjectId;
use lampas_model::direct3d as md;
use lampas_shader::access::{Binding, BindingAccess, BindingClass};
use lampas_shader::reflect::ShaderStage;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d12-access-hardware-{name}-{}",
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

fn launch(registry: &Path, name: &str, shaders: &Path) -> Result<Target, String> {
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_access_probe"));
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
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
        if text(&output.stdout).contains(name) && output_log(registry, name).is_some() {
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
        || reason.contains("device:")
        || reason.contains("probe error:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
        || reason.contains("reading ")
        || reason.contains("launch failed")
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

fn resource_named(capture: &lampas_direct3d::file::Capture, name: &str) -> ObjectId {
    capture
        .resources
        .values()
        .find(|resource| resource.name == name)
        .map(|resource| resource.id)
        .unwrap_or_else(|| panic!("capture holds no {name} resource"))
}

#[test]
fn dynamic_shader_access_traces_descriptor_arrays_hardware() {
    let shaders = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures");
    let directory = TempDir::new("direct");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match launch(&registry, "d3d12-access", &shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 access hardware test: {reason}");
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
            eprintln!("skipping Direct3D 12 access hardware test: {reason}");
            return;
        }
        panic!("{reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");
    let memory = run_ok(&registry, &["memory", &capture_arg, "--json"], "memory");
    let memory: serde_json::Value = serde_json::from_str(&memory).unwrap();
    assert!(
        memory["totals"]["resources"].as_u64().unwrap() > 0
            && memory["totals"]["bytes"].as_u64().unwrap() > 0,
        "memory misses captured resources:\n{memory}"
    );
    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("access capture load failed: {error}"));
    let frame = capture
        .frame_indices()
        .into_iter()
        .next()
        .expect("capture holds a frame");
    let dispatches: Vec<(u32, (u32, u32, u32))> = capture
        .frames
        .get(&frame)
        .expect("capture frame exists")
        .commands()
        .enumerate()
        .filter_map(|(index, command)| match command {
            md::Command::Dispatch { x, y, z } => Some((index as u32 + 1, (*x, *y, *z))),
            _ => None,
        })
        .collect();
    let direct_events: Vec<u32> = dispatches
        .iter()
        .filter(|(_, groups)| *groups == (1, 1, 1))
        .map(|(event, _)| *event)
        .collect();
    assert_eq!(direct_events.len(), 2, "{dispatches:?}");
    let first_event = direct_events[0];
    let second_event = direct_events[1];
    let heap_event = dispatches
        .iter()
        .find_map(|(event, groups)| (*groups == (3, 1, 1)).then_some(*event))
        .expect("capture holds the heap dispatch event");

    let first =
        lampas_direct3d::windows::dynamic_access(&capture, frame, first_event, true, 1 << 12)
            .expect("first dispatch dynamic access");
    let first_stage = first
        .stage(ShaderStage::Compute)
        .expect("first dispatch compute stage");
    assert!(
        first_stage.complete(),
        "first dispatch trace is incomplete: {first_stage:?}"
    );
    let read = BindingAccess::from_bools(true, false);
    let write = BindingAccess::from_bools(false, true);
    assert_eq!(
        first_stage.binding_access(Binding::new(BindingClass::ConstantBuffer, 0, 4), 0),
        Some(read)
    );
    assert_eq!(
        first_stage.binding_access(Binding::new(BindingClass::ConstantBuffer, 0, 0), 0),
        Some(read)
    );
    assert_eq!(
        first_stage.binding_access(Binding::new(BindingClass::ConstantBuffer, 0, 0), 1),
        None
    );
    assert_eq!(
        first_stage.binding_access(Binding::new(BindingClass::ShaderResource, 0, 0), 0),
        Some(read)
    );
    assert_eq!(
        first_stage.binding_access(Binding::new(BindingClass::ShaderResource, 0, 0), 1),
        None
    );
    assert_eq!(
        first_stage.binding_access(Binding::new(BindingClass::UnorderedAccess, 0, 0), 0),
        Some(write)
    );
    assert_eq!(
        first_stage.binding_access(Binding::new(BindingClass::UnorderedAccess, 0, 1), 0),
        Some(write)
    );
    assert_eq!(
        first_stage.binding_access(Binding::new(BindingClass::UnorderedAccess, 0, 1), 1),
        None
    );

    let second =
        lampas_direct3d::windows::dynamic_access(&capture, frame, second_event, true, 1 << 12)
            .expect("second dispatch dynamic access");
    let second_stage = second
        .stage(ShaderStage::Compute)
        .expect("second dispatch compute stage");
    assert!(
        second_stage.complete(),
        "second dispatch trace is incomplete: {second_stage:?}"
    );
    assert_eq!(
        second_stage.binding_access(Binding::new(BindingClass::ConstantBuffer, 0, 0), 0),
        None
    );
    assert_eq!(
        second_stage.binding_access(Binding::new(BindingClass::ConstantBuffer, 0, 0), 1),
        Some(read)
    );
    assert_eq!(
        second_stage.binding_access(Binding::new(BindingClass::ShaderResource, 0, 0), 0),
        None
    );
    assert_eq!(
        second_stage.binding_access(Binding::new(BindingClass::ShaderResource, 0, 0), 1),
        Some(read)
    );
    assert_eq!(
        second_stage.binding_access(Binding::new(BindingClass::UnorderedAccess, 0, 1), 0),
        None
    );
    assert_eq!(
        second_stage.binding_access(Binding::new(BindingClass::UnorderedAccess, 0, 1), 1),
        Some(write)
    );

    let heap_dynamic =
        lampas_direct3d::windows::dynamic_access(&capture, frame, heap_event, true, 1 << 12)
            .expect("heap dispatch dynamic access");
    let heap_stage = heap_dynamic
        .stage(ShaderStage::Compute)
        .expect("heap dispatch compute stage");
    assert!(
        heap_stage.complete(),
        "heap dispatch trace is incomplete: {heap_stage:?}"
    );
    let mut heap_indices: Vec<u32> = heap_stage.heaps.iter().map(|entry| entry.index).collect();
    heap_indices.sort_unstable();
    assert_eq!(heap_indices, vec![0, 1, 2], "{heap_stage:?}");
    assert!(
        heap_stage.heaps.iter().all(|entry| entry.access == write),
        "ResourceDescriptorHeap access must be write-only: {heap_stage:?}"
    );
    let heap_targets: [ObjectId; 4] =
        std::array::from_fn(|index| resource_named(&capture, &format!("heap-target-{index}")));
    for (index, target) in heap_targets.iter().enumerate().take(3) {
        let usage = run_ok(
            &registry,
            &[
                "usage",
                &capture_arg,
                &target.raw().to_string(),
                "--frame",
                &frame.to_string(),
                "--dynamic",
                "--json",
            ],
            "dynamic heap usage",
        );
        let parsed: serde_json::Value = serde_json::from_str(&usage).unwrap();
        let rows = parsed["rows"].as_array().unwrap();
        assert!(
            rows.iter().any(|row| {
                row["event"].as_u64() == Some(u64::from(heap_event)) && row["access"] == "write"
            }),
            "ResourceDescriptorHeap index {index} did not map to heap-target-{index}:\n{usage}"
        );
    }
    let unused_usage = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &heap_targets[3].raw().to_string(),
            "--frame",
            &frame.to_string(),
            "--dynamic",
            "--json",
        ],
        "unused dynamic heap usage",
    );
    let parsed: serde_json::Value = serde_json::from_str(&unused_usage).unwrap();
    assert!(
        !parsed["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["event"].as_u64() == Some(u64::from(heap_event))),
        "unexecuted ResourceDescriptorHeap index 3 must stay unused:\n{unused_usage}"
    );
    let static_heap_usage = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &heap_targets[0].raw().to_string(),
            "--frame",
            &frame.to_string(),
            "--json",
        ],
        "static heap usage",
    );
    let parsed: serde_json::Value = serde_json::from_str(&static_heap_usage).unwrap();
    assert!(
        parsed["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["event"].as_u64() == Some(u64::from(heap_event))
                && row["access"] == "write"),
        "static usage misses the ResourceDescriptorHeap write to heap-target-0:\n{static_heap_usage}"
    );
    let heap_reflection = run_ok(&registry, &["reflection", &capture_arg], "heap reflection");
    assert!(
        heap_reflection.lines().any(|line| {
            line.starts_with("heap ")
                && line.contains("heap=resource")
                && line.contains("kind=\"storage buffer\"")
                && line.contains("dynamic=1")
        }),
        "reflection misses the dynamic ResourceDescriptorHeap binding:\n{heap_reflection}"
    );
    let input1 = resource_named(&capture, "access-input-1");
    let params0 = resource_named(&capture, "params-0");
    let params1 = resource_named(&capture, "params-1");
    let target0 = resource_named(&capture, "access-target-0");
    let frame_arg = frame.to_string();
    let event_arg = second_event.to_string();

    let usage_dynamic = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &input1.raw().to_string(),
            "--frame",
            &frame_arg,
            "--dynamic",
        ],
        "dynamic usage",
    );
    assert!(
        usage_dynamic.lines().any(|line| {
            line.starts_with(&format!("{second_event} read"))
                && line.contains("elements=compute:0:0:1=read")
        }),
        "dynamic usage misses the executed descriptor array element:\n{usage_dynamic}"
    );
    assert!(
        !usage_dynamic
            .lines()
            .any(|line| line.starts_with(&format!("{first_event} "))),
        "dynamic usage kept the unexecuted descriptor array element:\n{usage_dynamic}"
    );
    let usage_static = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &input1.raw().to_string(),
            "--frame",
            &frame_arg,
        ],
        "static usage",
    );
    assert!(
        usage_static
            .lines()
            .any(|line| line.starts_with(&format!("{first_event} read")))
            && usage_static
                .lines()
                .any(|line| line.starts_with(&format!("{second_event} read"))),
        "static usage should keep the conservative descriptor array edge:\n{usage_static}"
    );
    let usage_json = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &input1.raw().to_string(),
            "--frame",
            &frame_arg,
            "--dynamic",
            "--json",
        ],
        "dynamic usage json",
    );
    let parsed: serde_json::Value = serde_json::from_str(&usage_json).unwrap();
    let rows = parsed["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{usage_json}");
    assert_eq!(rows[0]["event"], second_event);
    assert_eq!(rows[0]["elements"][0]["set"], 0);
    assert_eq!(rows[0]["elements"][0]["binding"], 0);
    assert_eq!(rows[0]["elements"][0]["element"], 1);
    assert_eq!(rows[0]["elements"][0]["access"], "read");

    let params_usage = run_ok(
        &registry,
        &[
            "usage",
            &capture_arg,
            &params1.raw().to_string(),
            "--frame",
            &frame_arg,
            "--dynamic",
        ],
        "dynamic constant buffer usage",
    );
    assert!(
        params_usage.lines().any(|line| {
            line.starts_with(&format!("{second_event} read"))
                && line.contains("elements=compute:0:0:1=read")
        }) && !params_usage
            .lines()
            .any(|line| line.starts_with(&format!("{first_event} "))),
        "dynamic constant buffer usage did not converge:\n{params_usage}"
    );

    let constants = run_ok(
        &registry,
        &[
            "constants",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--dynamic",
            "--json",
        ],
        "dynamic constants",
    );
    let parsed: serde_json::Value = serde_json::from_str(&constants).unwrap();
    let bindings = parsed["bindings"].as_array().unwrap();
    let params_row = |name: &str| {
        bindings
            .iter()
            .find(|binding| binding["stage"] == "compute" && binding["name"] == name)
            .unwrap_or_else(|| panic!("dynamic constants miss {name}:\n{constants}"))
    };
    assert_eq!(
        params_row("params[0]")["resource"].as_u64(),
        Some(u64::from(params0.raw())),
        "{constants}"
    );
    assert_eq!(params_row("params[0]")["access"], "unused", "{constants}");
    assert_eq!(
        params_row("params[1]")["resource"].as_u64(),
        Some(u64::from(params1.raw())),
        "{constants}"
    );
    assert_eq!(params_row("params[1]")["access"], "read", "{constants}");
    let elements = parsed["elements"].as_array().unwrap();
    assert!(
        elements.iter().any(|element| {
            element["stage"] == "compute"
                && element["set"] == 0
                && element["binding"] == 0
                && element["element"] == 1
                && element["access"] == "read"
        }),
        "dynamic constants miss the executed element:\n{constants}"
    );
    assert!(
        !elements.iter().any(|element| {
            element["stage"] == "compute"
                && element["set"] == 0
                && element["binding"] == 0
                && element["element"] == 0
        }),
        "dynamic constants kept the unexecuted element:\n{constants}"
    );

    let output = resource_named(&capture, "access-output");
    let reflection = run_ok(&registry, &["reflection", &capture_arg], "reflection");
    let shader_label = reflection
        .lines()
        .find_map(|line| {
            let mut tokens = line.split_whitespace();
            (tokens.next()? == "binding").then_some(())?;
            let label = tokens.next()?;
            let rest = tokens.collect::<String>();
            (rest.contains("name=output") && rest.contains("kind=\"storagebuffer\""))
                .then(|| label.to_owned())
        })
        .unwrap_or_else(|| {
            panic!("reflection misses the structured output binding:\n{reflection}")
        });
    assert!(
        reflection.contains("name=output size=4"),
        "structured output reflection misses its element size:\n{reflection}"
    );
    assert!(
        reflection.contains("path=- offset=0 size=4 type=uint"),
        "structured output reflection misses its element layout:\n{reflection}"
    );
    let output_arg = output.raw().to_string();
    let expected_bytes = capture
        .content(frame, output, lampas_model::ContentStage::End)
        .expect("structured output end content");
    let expected: Vec<u32> = expected_bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect();
    assert_eq!(expected.len(), 4);
    let rows = run_ok(
        &registry,
        &[
            "buffer",
            &capture_arg,
            "--resource",
            &output_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "end",
            "--shader",
            &shader_label,
            "--binding",
            "output",
            "--json",
        ],
        "structured buffer rows",
    );
    let parsed: serde_json::Value = serde_json::from_str(&rows).unwrap();
    assert_eq!(parsed["layout"], "uint");
    assert_eq!(parsed["stride"], 4);
    assert_eq!(parsed["selected"], 4);
    assert_eq!(
        parsed["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["values"].as_u64().unwrap() as u32)
            .collect::<Vec<_>>(),
        expected,
        "{rows}"
    );
    let paged = run_ok(
        &registry,
        &[
            "buffer",
            &capture_arg,
            "--resource",
            &output_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "end",
            "--shader",
            &shader_label,
            "--binding",
            "output",
            "--page",
            "0",
            "--page-size",
            "2",
            "--json",
        ],
        "structured buffer paging",
    );
    let parsed: serde_json::Value = serde_json::from_str(&paged).unwrap();
    assert_eq!(parsed["page"], 0);
    assert_eq!(parsed["shown"], 2);
    assert_eq!(parsed["rows"][1]["index"], 1);
    assert_eq!(
        parsed["rows"][1]["values"].as_u64().unwrap() as u32,
        expected[1]
    );
    let csv_path = registry.join("structured.csv");
    let csv_arg = csv_path.to_string_lossy().into_owned();
    run_ok(
        &registry,
        &[
            "buffer",
            &capture_arg,
            "--resource",
            &output_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "end",
            "--shader",
            &shader_label,
            "--binding",
            "output",
            "--out",
            &csv_arg,
        ],
        "structured buffer export",
    );
    let csv = std::fs::read_to_string(&csv_path).expect("structured CSV export");
    assert!(csv.starts_with("index,offset,value\n0,0,"), "{csv}");
    assert_eq!(csv.lines().count(), 5, "{csv}");
    run_ok(
        &registry,
        &[
            "buffer",
            &capture_arg,
            "--resource",
            &output_arg,
            "--frame",
            &frame_arg,
            "--event",
            &event_arg,
            "--stage",
            "end",
            "--validate",
            "--shader",
            &shader_label,
            "--binding",
            "output",
            "--json",
        ],
        "structured buffer event content",
    );

    let history_dynamic = run_ok(
        &registry,
        &[
            "history",
            &capture_arg,
            "0",
            "0",
            "--resource",
            &target0.raw().to_string(),
            "--frame",
            &frame_arg,
            "--dynamic",
            "--json",
        ],
        "dynamic history",
    );
    let parsed: serde_json::Value = serde_json::from_str(&history_dynamic).unwrap();
    let writers = parsed["writers"].as_array().unwrap();
    assert_eq!(writers.len(), 1, "{history_dynamic}");
    assert_eq!(writers[0]["event"], first_event, "{history_dynamic}");
    assert_eq!(writers[0]["elements"][0]["set"], 0);
    assert_eq!(writers[0]["elements"][0]["binding"], 1);
    assert_eq!(writers[0]["elements"][0]["element"], 0);
    assert_eq!(writers[0]["elements"][0]["access"], "write");
    let history_static = run_ok(
        &registry,
        &[
            "history",
            &capture_arg,
            "0",
            "0",
            "--resource",
            &target0.raw().to_string(),
            "--frame",
            &frame_arg,
            "--json",
        ],
        "static history",
    );
    let parsed: serde_json::Value = serde_json::from_str(&history_static).unwrap();
    assert_eq!(
        parsed["writers"].as_array().unwrap().len(),
        2,
        "static history keeps both conservative descriptor array writers: {history_static}"
    );

    let flow = run_ok(
        &registry,
        &[
            "flow",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--dynamic",
            "--json",
        ],
        "dynamic flow",
    );
    let parsed: serde_json::Value = serde_json::from_str(&flow).unwrap();
    assert_eq!(parsed["event"], second_event, "{flow}");
    assert!(
        !parsed["downstream"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edge| edge["resource"].as_u64() == Some(u64::from(target0.raw()))),
        "dynamic flow kept the resource only written by the earlier dispatch:\n{flow}"
    );
}
