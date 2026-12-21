#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_core::ObjectId;
use lampas_model::direct3d11 as md;
use lampas_shader::access::{Binding, BindingAccess, BindingClass};
use lampas_shader::reflect::ShaderStage;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d11-access-hardware-{name}-{}",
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

fn launch(
    registry: &Path,
    name: &str,
    shaders: &Path,
    view_each_frame: bool,
) -> Result<Target, String> {
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d11_access_probe"));
    let mut command = Command::new(env!("CARGO_BIN_EXE_lampas"));
    command
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER_DIR", shaders);
    if view_each_frame {
        command.env("LAMPAS_PROBE_VIEW_EACH_FRAME", "1");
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
    reason.contains("probe error:")
        || reason.contains("device:")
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

#[test]
fn direct3d11_capture_survives_views_created_after_finish_hardware() {
    let shaders = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures");
    let directory = TempDir::new("post-finish");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match launch(&registry, "d3d11-post-finish", &shaders, true) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 11 post finish view hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("access probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("post.lcap");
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
            eprintln!("skipping Direct3D 11 post finish view hardware test: {reason}");
            return;
        }
        panic!("{reason}");
    }
    std::thread::sleep(Duration::from_millis(500));
    let log = output_log(&registry, &target.name).unwrap_or_default();
    assert!(
        !log.contains("is not tracked by the capture") && !log.contains("w Direct3D 11"),
        "capture hooks failed after the capture finished:\n{log}"
    );
    run_ok(&registry, &["validate", &capture_arg], "capture validation");
    drop(target);
}

#[test]
fn dynamic_shader_access_traces_direct3d11_resources_hardware() {
    let shaders = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures");
    let directory = TempDir::new("direct");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match launch(&registry, "d3d11-access", &shaders, false) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 11 access hardware test: {reason}");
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
            eprintln!("skipping Direct3D 11 access hardware test: {reason}");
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
        lampas_direct3d::d3d11::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("access capture load failed: {error}"));
    let frame = capture
        .frame_indices()
        .into_iter()
        .next()
        .expect("capture holds a frame");
    let commands = &capture.frames[&frame].commands;
    let dispatches: Vec<u32> = commands
        .iter()
        .enumerate()
        .filter(|(_, command)| matches!(command, md::Command::Dispatch { .. }))
        .map(|(index, _)| index as u32 + 1)
        .collect();
    assert_eq!(dispatches.len(), 2, "probe dispatch events: {dispatches:?}");
    let first = dispatches[0];
    let second = dispatches[1];

    let first_access = lampas_direct3d::windows::dynamic_access_d3d11(&capture, frame, first, true)
        .expect("first dispatch dynamic access");
    let first_stage = first_access
        .stage(ShaderStage::Compute)
        .expect("first dispatch compute stage");
    assert!(
        first_stage.complete(),
        "first dispatch trace is incomplete: {first_stage:?}"
    );
    let read = BindingAccess::from_bools(true, false);
    let write = BindingAccess::from_bools(false, true);
    let constant = |register| Binding::new(BindingClass::ConstantBuffer, 0, register);
    let resource = |register| Binding::new(BindingClass::ShaderResource, 0, register);
    let uav = |register| Binding::new(BindingClass::UnorderedAccess, 0, register);
    assert_eq!(first_stage.binding_access(constant(0), 0), Some(read));
    assert_eq!(first_stage.binding_access(constant(1), 0), Some(read));
    assert_eq!(first_stage.binding_access(constant(2), 0), None);
    assert_eq!(first_stage.binding_access(resource(0), 0), Some(read));
    assert_eq!(first_stage.binding_access(resource(1), 0), None);
    assert_eq!(first_stage.binding_access(uav(0), 0), None);
    assert_eq!(first_stage.binding_access(uav(1), 0), Some(write));

    let second_access =
        lampas_direct3d::windows::dynamic_access_d3d11(&capture, frame, second, true)
            .expect("second dispatch dynamic access");
    let second_stage = second_access
        .stage(ShaderStage::Compute)
        .expect("second dispatch compute stage");
    assert!(
        second_stage.complete(),
        "second dispatch trace is incomplete: {second_stage:?}"
    );
    assert_eq!(second_stage.binding_access(constant(0), 0), None);
    assert_eq!(second_stage.binding_access(constant(1), 0), Some(read));
    assert_eq!(second_stage.binding_access(constant(2), 0), Some(read));
    assert_eq!(second_stage.binding_access(resource(0), 0), None);
    assert_eq!(second_stage.binding_access(resource(1), 0), Some(read));
    assert_eq!(second_stage.binding_access(uav(0), 0), Some(write));
    assert_eq!(second_stage.binding_access(uav(1), 0), Some(write));

    let textures: Vec<ObjectId> = capture
        .resources
        .values()
        .filter(|resource| {
            matches!(
                &resource.resource.kind,
                md::ResourceKind::Texture2D(desc)
                    if desc.width == 2 && desc.height == 2 && desc.bind_flags == 8
            )
        })
        .map(|resource| resource.id)
        .collect();
    assert_eq!(textures.len(), 2, "input textures: {textures:?}");
    let input1 = textures[1];
    let target0 = capture
        .resources
        .values()
        .find(|resource| {
            matches!(
                &resource.resource.kind,
                md::ResourceKind::Texture2D(desc)
                    if desc.width == 2 && desc.height == 2 && desc.bind_flags & 0x80 != 0
            )
        })
        .map(|resource| resource.id)
        .expect("capture holds access target texture");
    let frame_arg = frame.to_string();
    let first_arg = first.to_string();
    let second_arg = second.to_string();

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
            line.starts_with(&format!("{second} read"))
                && line.contains("elements=compute:0:1:0=read")
        }),
        "dynamic usage misses the executed resource access:\n{usage_dynamic}"
    );
    assert!(
        !usage_dynamic
            .lines()
            .any(|line| line.starts_with(&format!("{first} "))),
        "dynamic usage kept the unexecuted branch access:\n{usage_dynamic}"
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
            .any(|line| line.starts_with(&format!("{first} read")))
            && usage_static
                .lines()
                .any(|line| line.starts_with(&format!("{second} read"))),
        "static usage should keep the conservative branch edge:\n{usage_static}"
    );
    let constants = run_ok(
        &registry,
        &[
            "constants",
            &capture_arg,
            &second_arg,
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
    assert!(
        constant_line("Params").contains("access=unused"),
        "{constants}"
    );
    assert!(
        constant_line("Control").contains("access=read"),
        "{constants}"
    );
    assert!(
        constant_line("Extra").contains("access=read"),
        "{constants}"
    );
    assert!(
        constants
            .lines()
            .any(|line| { line == "element stage=compute set=0 binding=1 element=0 access=read" }),
        "dynamic constants miss the executed binding 1:\n{constants}"
    );
    assert!(
        constants
            .lines()
            .any(|line| { line == "element stage=compute set=0 binding=2 element=0 access=read" }),
        "dynamic constants miss the executed binding 2:\n{constants}"
    );
    assert!(
        !constants.lines().any(|line| {
            line.starts_with("element ")
                && line.contains("stage=compute")
                && line.contains("set=0 binding=0 ")
        }),
        "dynamic constants kept the unexecuted binding:\n{constants}"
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
            line.starts_with(&format!("event {second} "))
                && line.contains("elements=compute:0:0:0=write")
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
        "static history keeps both conservative branch writers:\n{history_static}"
    );

    let flow = run_ok(
        &registry,
        &[
            "flow",
            &capture_arg,
            &first_arg,
            "--frame",
            &frame_arg,
            "--dynamic",
        ],
        "dynamic flow",
    );
    assert!(
        flow.lines()
            .any(|line| line.starts_with(&format!("flow frame={frame} event={first} "))),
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
            panic!("dynamic flow kept the resource only written by the other branch:\n{flow}");
        }
    }
}
