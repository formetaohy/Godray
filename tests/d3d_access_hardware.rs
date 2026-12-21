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
    let memory = run_ok(&registry, &["memory", &capture_arg], "memory");
    let memory_header = memory.lines().next().unwrap_or_default();
    assert!(
        memory_header.starts_with("memory frame=")
            && !memory_header.contains("resources=0 ")
            && !memory_header.contains("bytes=0B"),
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
            ],
            "dynamic heap usage",
        );
        assert!(
            usage
                .lines()
                .any(|line| line.starts_with(&format!("{heap_event} write "))),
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
        ],
        "unused dynamic heap usage",
    );
    assert!(
        !unused_usage
            .lines()
            .any(|line| line.starts_with(&format!("{heap_event} "))),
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
        ],
        "static heap usage",
    );
    assert!(
        static_heap_usage
            .lines()
            .any(|line| line.starts_with(&format!("{heap_event} write "))),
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
        ],
        "dynamic constants",
    );
    let constant_line = |name: &str| {
        constants
            .lines()
            .find(|line| {
                line.starts_with("constant ")
                    && line.contains("stage=compute")
                    && line.contains(&format!("name={name}"))
            })
            .unwrap_or_else(|| panic!("dynamic constants miss {name}:\n{constants}"))
    };
    let params0_line = constant_line("params[0]");
    assert!(
        params0_line.contains(&format!("resource={}", params0.raw())),
        "{constants}"
    );
    assert!(params0_line.contains("access=unused"), "{constants}");
    let params1_line = constant_line("params[1]");
    assert!(
        params1_line.contains(&format!("resource={}", params1.raw())),
        "{constants}"
    );
    assert!(params1_line.contains("access=read"), "{constants}");
    assert!(
        constants
            .lines()
            .any(|line| { line == "element stage=compute set=0 binding=0 element=1 access=read" }),
        "dynamic constants miss the executed element:\n{constants}"
    );
    assert!(
        !constants.lines().any(|line| {
            line.starts_with("element ")
                && line.contains("stage=compute")
                && line.contains("set=0 binding=0 element=0 ")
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
        ],
        "structured buffer rows",
    );
    let rows_header = rows.lines().next().unwrap_or_default();
    assert!(rows_header.contains("layout=uint"), "{rows}");
    assert!(rows_header.contains("stride=4"), "{rows}");
    assert!(rows_header.contains("selected=4"), "{rows}");
    let parsed_rows: Vec<u32> = rows
        .lines()
        .skip_while(|line| !line.starts_with("columns "))
        .skip(1)
        .map(|line| {
            line.split_whitespace()
                .next_back()
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(|| panic!("unparseable buffer row {line:?}:\n{rows}"))
        })
        .collect();
    assert_eq!(parsed_rows, expected, "{rows}");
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
        ],
        "structured buffer paging",
    );
    let paged_header = paged.lines().next().unwrap_or_default();
    assert!(paged_header.contains("page=0"), "{paged}");
    assert!(paged_header.contains("shown=2"), "{paged}");
    let paged_rows: Vec<(u32, u32)> = paged
        .lines()
        .skip_while(|line| !line.starts_with("columns "))
        .skip(1)
        .map(|line| {
            let mut tokens = line.split_whitespace();
            (
                tokens.next().unwrap().parse().unwrap(),
                tokens.next_back().unwrap().parse().unwrap(),
            )
        })
        .collect();
    assert_eq!(paged_rows.len(), 2, "{paged}");
    assert_eq!(paged_rows[1].0, 1, "{paged}");
    assert_eq!(paged_rows[1].1, expected[1], "{paged}");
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
        ],
        "dynamic history",
    );
    assert!(
        history_dynamic
            .lines()
            .any(|line| line.starts_with("mip=") && line.contains("writers=1")),
        "dynamic history misses its single writer:\n{history_dynamic}"
    );
    assert!(
        history_dynamic.lines().any(|line| {
            line.starts_with(&format!("event {first_event} "))
                && line.contains("elements=compute:0:1:0=write")
        }),
        "dynamic history misses the executed writer:\n{history_dynamic}"
    );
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
        ],
        "static history",
    );
    assert!(
        history_static
            .lines()
            .any(|line| line.starts_with("mip=") && line.contains("writers=2")),
        "static history keeps both conservative descriptor array writers:\n{history_static}"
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
        ],
        "dynamic flow",
    );
    assert!(
        flow.lines()
            .any(|line| line.starts_with(&format!("flow frame={frame} event={second_event} "))),
        "{flow}"
    );
    let mut downstream = false;
    for line in flow.lines() {
        if line.starts_with("upstream ") {
            downstream = false;
        } else if line.starts_with("downstream ") {
            downstream = true;
        } else if downstream
            && line.starts_with("edge ")
            && line.contains(&format!("resource={} ", target0.raw()))
        {
            panic!("dynamic flow kept the resource only written by the earlier dispatch:\n{flow}");
        }
    }
}
