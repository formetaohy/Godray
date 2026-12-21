#![cfg(target_os = "windows")]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-geometry-hardware-{name}-{}-{sequence}",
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

fn dxc() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("dxc.exe")];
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

fn fxc() -> Option<PathBuf> {
    let direct = Command::new("fxc.exe")
        .arg("/?")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if direct.is_ok() {
        return Some(PathBuf::from("fxc.exe"));
    }
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => return None,
    };
    for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Ok(root) = std::env::var(variable) else {
            continue;
        };
        let bin = PathBuf::from(root)
            .join("Windows Kits")
            .join("10")
            .join("bin");
        let Ok(entries) = std::fs::read_dir(&bin) else {
            continue;
        };
        let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let parts = name
                    .to_string_lossy()
                    .split('.')
                    .map(str::parse::<u32>)
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                Some((parts, entry.path()))
            })
            .collect();
        versions.sort_by(|left, right| right.0.cmp(&left.0));
        for (_, path) in versions {
            let candidate = path.join(arch).join("fxc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn compile_with_dxc(
    directory: &Path,
    shader: &str,
    target: &str,
    entry: &str,
    output_name: &str,
) -> Result<(), String> {
    let Some(dxc) = dxc() else {
        return Err("dxc is not installed".to_owned());
    };
    let output = directory.join(output_name);
    let status = Command::new(dxc)
        .arg("-T")
        .arg(target)
        .arg("-E")
        .arg(entry)
        .arg(shader)
        .arg("-Fo")
        .arg(&output)
        .output()
        .unwrap();
    if !status.status.success() {
        return Err(format!("dxc failed: {}", text(&status.stderr)));
    }
    Ok(())
}

fn compile_with_fxc(
    directory: &Path,
    shader: &str,
    target: &str,
    entry: &str,
    output_name: &str,
) -> Result<(), String> {
    let Some(fxc) = fxc() else {
        return Err("fxc is not installed".to_owned());
    };
    let output = directory.join(output_name);
    let status = Command::new(fxc)
        .arg("/nologo")
        .arg("/T")
        .arg(target)
        .arg("/E")
        .arg(entry)
        .arg("/Fo")
        .arg(&output)
        .arg(shader)
        .output()
        .unwrap();
    if !status.status.success() {
        return Err(format!("fxc failed: {}", text(&status.stderr)));
    }
    Ok(())
}

const FIXTURE: &str = "tests/fixtures/d3d_geometry_probe.hlsl";

fn compile_geometry_shaders(
    directory: &Path,
    d3d11: bool,
    dxbc: bool,
    mode: &str,
) -> Result<(), String> {
    for (target, entry, name) in [
        ("vs", "vs_main", "vs.cso"),
        ("ps", "ps_main", "ps.cso"),
        ("gs", "gs_main", "gs.cso"),
        ("hs", "hs_main", "hs.cso"),
        ("ds", "ds_main", "ds.cso"),
    ] {
        if d3d11 || dxbc {
            compile_with_fxc(directory, FIXTURE, &format!("{target}_5_0"), entry, name)?;
        } else if mode.starts_with("generic_") {
            compile_with_dxc(directory, FIXTURE, &format!("{target}_6_8"), entry, name)?;
        } else {
            compile_with_dxc(directory, FIXTURE, &format!("{target}_6_0"), entry, name)?;
        }
    }
    if mode == "draw_auto" {
        for (target, entry, name) in [
            ("vs", "auto_vs_main", "auto_vs.cso"),
            ("vs", "auto_draw_vs_main", "auto_draw_vs.cso"),
            ("ps", "auto_ps_main", "auto_ps.cso"),
            ("gs", "auto_gs_main", "auto_gs.cso"),
        ] {
            compile_with_fxc(directory, FIXTURE, &format!("{target}_5_0"), entry, name)?;
        }
    }
    Ok(())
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

fn launch_probe(
    registry: &Path,
    name: &str,
    directory: &Path,
    mode: &str,
    instances: u32,
    d3d11: bool,
) -> Result<Target, String> {
    let probe = if d3d11 {
        env!("CARGO_BIN_EXE_lampas_d3d11_geometry_probe")
    } else {
        env!("CARGO_BIN_EXE_lampas_d3d12_geometry_probe")
    };
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER_DIR", directory)
        .env("LAMPAS_PROBE_MODE", mode)
        .env("LAMPAS_PROBE_INSTANCES", instances.to_string())
        .output()
        .unwrap();
    if !output.status.success() {
        return Err(format!(
            "launch failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        ));
    }
    Ok(Target {
        registry: registry.to_path_buf(),
        name: name.to_owned(),
    })
}

fn wait_alive(registry: &Path, name: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let output = lampas(registry, &["targets"]);
        if text(&output.stdout).contains(name) {
            return;
        }
        if Instant::now() >= deadline {
            panic!("target {name} never appeared in the registry");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip_reason(error: &str) -> bool {
    error.contains("dxc is not installed")
        || error.contains("fxc is not installed")
        || error.contains("device:")
        || error.contains("DXGI")
        || error.contains("not running")
        || error.contains("mesh_shader unsupported")
        || error.contains("generic program")
}

fn capture_frame(registry: &Path, name: &str, destination: &Path) -> Result<(), String> {
    let path = destination.to_string_lossy().into_owned();
    let output = lampas(
        registry,
        &[
            "capture",
            "--target",
            name,
            "--frames",
            "2",
            "--timeout",
            "20",
            "--out",
            &path,
        ],
    );
    if !output.status.success() {
        return Err(format!(
            "capture failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        ));
    }
    Ok(())
}

fn draw_event(registry: &Path, capture: &Path) -> u32 {
    let path = capture.to_string_lossy().into_owned();
    let output = lampas(registry, &["events", &path]);
    let listing = text(&output.stdout);
    for line in listing.lines().rev() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("event ") else {
            continue;
        };
        let Some((id, command)) = rest.split_once(' ') else {
            continue;
        };
        if command.starts_with("draw")
            || command.starts_with("execute-command-list")
            || command.starts_with("execute-indirect")
        {
            return id.parse().expect("event id");
        }
    }
    panic!("capture has no draw event:\n{listing}");
}

fn export_obj(
    registry: &Path,
    capture: &Path,
    event: u32,
    instance: u32,
    out: &Path,
    cage: bool,
) -> Result<String, String> {
    let capture_arg = capture.to_string_lossy().into_owned();
    let out_arg = out.to_string_lossy().into_owned();
    let event_arg = event.to_string();
    let instance_arg = instance.to_string();
    let mut arguments = vec![
        "geometry",
        &capture_arg,
        &event_arg,
        "--instance",
        &instance_arg,
        "--out",
        &out_arg,
        "--force",
    ];
    if cage {
        arguments.push("--cage");
    }
    let output = lampas(registry, &arguments);
    if !output.status.success() {
        return Err(format!(
            "geometry export failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        ));
    }
    let obj = std::fs::read_to_string(out).map_err(|error| format!("obj read: {error}"))?;
    let header = text(&output.stdout);
    if !header.contains("wrote") {
        return Err(format!("geometry export output missing:\n{header}"));
    }
    Ok(obj)
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Point([u32; 3]);

struct MeshObj {
    vertices: Vec<Point>,
    primitives: Vec<Vec<Point>>,
    lines: Vec<String>,
}

impl MeshObj {
    fn parse(obj: &str) -> Self {
        let mut vertices = Vec::new();
        let mut primitives = Vec::new();
        let mut lines = Vec::new();
        for line in obj.lines() {
            if let Some(rest) = line.strip_prefix("v ") {
                let values: Vec<f32> = rest
                    .split_whitespace()
                    .take(3)
                    .map(|value| value.parse::<f32>().expect("vertex coordinate"))
                    .collect();
                assert_eq!(values.len(), 3, "vertex has three coordinates: {line}");
                vertices.push(Point([
                    values[0].to_bits(),
                    values[1].to_bits(),
                    values[2].to_bits(),
                ]));
                lines.push(line.to_owned());
            } else if let Some(rest) = line.strip_prefix("f ").or_else(|| line.strip_prefix("l ")) {
                let mut corners = Vec::new();
                for token in rest.split_whitespace() {
                    let index: usize = token
                        .split('/')
                        .next()
                        .expect("index")
                        .parse()
                        .expect("vertex index");
                    corners.push(vertices[index - 1].clone());
                }
                primitives.push(corners);
                lines.push(line.to_owned());
            } else if line.starts_with('p') {
                let mut corners = Vec::new();
                for token in line.split_whitespace().skip(1) {
                    let index: usize = token.split('/').next().unwrap().parse().unwrap();
                    corners.push(vertices[index - 1].clone());
                }
                primitives.push(corners);
                lines.push(line.to_owned());
            }
        }
        Self {
            vertices,
            primitives,
            lines,
        }
    }

    fn unique_vertices(&self) -> BTreeSet<Point> {
        self.vertices.iter().cloned().collect()
    }

    fn canonical_primitives(&self) -> Vec<Vec<Point>> {
        let mut primitives: Vec<Vec<Point>> = self
            .primitives
            .iter()
            .map(|corners| {
                let mut corners = corners.clone();
                corners.sort();
                corners
            })
            .collect();
        primitives.sort();
        primitives
    }
}

struct ApiCapture {
    capture: PathBuf,
    event: u32,
    directory: TempDir,
    registry: PathBuf,
}

impl Drop for ApiCapture {
    fn drop(&mut self) {
        let _ = lampas(
            &self.registry,
            &[
                "stop",
                "--target",
                &format!("capture-{}", self.event),
                "--timeout",
                "1",
            ],
        );
    }
}

fn capture_api_format(
    name: &str,
    mode: &str,
    instances: u32,
    d3d11: bool,
    dxbc: bool,
) -> Result<ApiCapture, String> {
    let directory = TempDir::new(name);
    let shaders = directory
        .path()
        .join(if d3d11 { "shaders11" } else { "shaders12" });
    std::fs::create_dir_all(&shaders).unwrap();
    compile_geometry_shaders(&shaders, d3d11, dxbc, mode)?;
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target_name = format!("probe-{name}");
    let target = launch_probe(&registry, &target_name, &shaders, mode, instances, d3d11)?;
    wait_alive(&registry, &target_name);
    let capture = directory.path().join(format!("{name}.lcap"));
    if let Err(reason) = capture_frame(&registry, &target_name, &capture) {
        if skip_reason(&reason) {
            return Err(reason);
        }
        drop(target);
        return Err(reason);
    }
    assert!(capture.is_file(), "capture file exists");
    let event = draw_event(&registry, &capture);
    drop(target);
    let _ = lampas(
        &registry,
        &["stop", "--target", &target_name, "--timeout", "5"],
    );
    Ok(ApiCapture {
        capture,
        event,
        directory,
        registry,
    })
}

fn capture_pair_format(
    name: &str,
    mode: &str,
    instances: u32,
    dxbc: bool,
) -> Option<(ApiCapture, ApiCapture)> {
    let d3d11 = match capture_api_format(&format!("{name}-d11"), mode, instances, true, true) {
        Ok(capture) => capture,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 11/12 geometry {name} hardware test: {reason}");
            return None;
        }
        Err(reason) => panic!("Direct3D 11 setup failed: {reason}"),
    };
    let d3d12 = match capture_api_format(&format!("{name}-d12"), mode, instances, false, dxbc) {
        Ok(capture) => capture,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 11/12 geometry {name} hardware test: {reason}");
            return None;
        }
        Err(reason) => panic!("Direct3D 12 setup failed: {reason}"),
    };
    Some((d3d11, d3d12))
}

fn capture_pair(name: &str, mode: &str, instances: u32) -> Option<(ApiCapture, ApiCapture)> {
    capture_pair_format(name, mode, instances, false)
}

fn exported(capture: &ApiCapture, instance: u32, cage: bool, label: &str) -> MeshObj {
    let out = capture
        .directory
        .path()
        .join(format!("{label}-{instance}.obj"));
    let obj = export_obj(
        &capture.registry,
        &capture.capture,
        capture.event,
        instance,
        &out,
        cage,
    )
    .unwrap_or_else(|error| panic!("{label} instance {instance}: {error}"));
    MeshObj::parse(&obj)
}

fn assert_exact_parity(name: &str, mode: &str, instances: u32) {
    let Some((d11, d12)) = capture_pair(name, mode, instances) else {
        return;
    };
    for instance in 0..instances {
        let left = exported(&d11, instance, false, &format!("d11-{name}"));
        let right = exported(&d12, instance, false, &format!("d12-{name}"));
        assert_eq!(
            left.lines, right.lines,
            "{name} instance {instance} OBJ body must match byte for byte"
        );
    }
}

#[test]
fn stack_symbols_hardware() {
    let capture = match capture_api_format("stack-symbols", "vertex", 1, false, false) {
        Ok(capture) => capture,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 12 stack symbol hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 stack symbol setup failed: {reason}"),
    };
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_geometry_probe"));
    if !probe.with_extension("pdb").is_file() {
        eprintln!("skipping Direct3D 12 stack symbol hardware test: probe PDB is missing");
        return;
    }
    let symbols = probe.parent().expect("probe directory");
    let symbols_arg = symbols.to_string_lossy().into_owned();
    let capture_arg = capture.capture.to_string_lossy().into_owned();
    let event_arg = capture.event.to_string();
    let output = lampas(
        &capture.registry,
        &[
            "stack",
            &capture_arg,
            "--event",
            &event_arg,
            "--symbols",
            &symbols_arg,
        ],
    );
    let listing = text(&output.stdout);
    assert!(
        output.status.success(),
        "stack failed:\nstdout:{listing}\nstderr:{}",
        text(&output.stderr)
    );
    assert!(
        listing.contains("lampas_d3d12_geometry_probe.exe+"),
        "stack listing lacks probe module:\n{listing}"
    );
    assert!(
        listing.contains("symbol=") || listing.contains("source="),
        "stack listing lacks symbols resolved from the real probe PDB:\n{listing}"
    );
    eprintln!("{listing}");
}

#[test]
fn instrumentation_counts_and_values_hardware() {
    for dxbc in [true, false] {
        let capture = match capture_api_format(
            if dxbc {
                "instrumentation-dxbc"
            } else {
                "instrumentation-dxil"
            },
            "vertex",
            3,
            false,
            dxbc,
        ) {
            Ok(capture) => capture,
            Err(reason) if skip_reason(&reason) => {
                eprintln!("skipping Direct3D 12 instrumentation hardware test: {reason}");
                return;
            }
            Err(reason) => panic!("Direct3D 12 instrumentation setup failed: {reason}"),
        };
        let capture_arg = capture.capture.to_string_lossy().into_owned();
        let event_arg = capture.event.to_string();
        let output = lampas(
            &capture.registry,
            &[
                "instrumentation",
                &capture_arg,
                "--event",
                &event_arg,
                "--stage",
                "vertex",
                "--validate",
            ],
        );
        let listing = text(&output.stdout);
        assert!(
            output.status.success(),
            "instrumentation failed:\nstdout:{listing}\nstderr:{}",
            text(&output.stderr)
        );
        assert!(listing.contains("stage vertex pipeline"), "{listing}");
        assert!(listing.contains("block index=0 count=18"), "{listing}");
        assert!(
            listing.contains("instruction index=0 block=0 count=18"),
            "{listing}"
        );
        let output = lampas(
            &capture.registry,
            &[
                "instrumentation",
                &capture_arg,
                "--event",
                &event_arg,
                "--stage",
                "vertex",
                "--vertex",
                "2",
                "--instance",
                "1",
                "--validate",
            ],
        );
        let listing = text(&output.stdout);
        assert!(
            output.status.success(),
            "instrumentation values failed:\nstdout:{listing}\nstderr:{}",
            text(&output.stderr)
        );
        assert!(listing.contains("trace pipeline"), "{listing}");
        assert!(
            listing.contains("invocation vertex 2 instance 1"),
            "{listing}"
        );
    }
}

#[test]
fn instrumentation_direct3d11_hardware() {
    let capture = match capture_api_format("instrumentation-d3d11", "vertex", 3, true, true) {
        Ok(capture) => capture,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 11 instrumentation hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 11 instrumentation setup failed: {reason}"),
    };
    let capture_arg = capture.capture.to_string_lossy().into_owned();
    let event_arg = capture.event.to_string();
    let output = lampas(
        &capture.registry,
        &[
            "instrumentation",
            &capture_arg,
            "--event",
            &event_arg,
            "--stage",
            "vertex",
            "--validate",
        ],
    );
    let listing = text(&output.stdout);
    assert!(
        output.status.success(),
        "instrumentation failed:\nstdout:{listing}\nstderr:{}",
        text(&output.stderr)
    );
    assert!(listing.contains("stage vertex shader"), "{listing}");
    assert!(listing.contains("block index=0 count=18"), "{listing}");
    assert!(
        listing.contains("instruction index=0 block=0 count=18"),
        "{listing}"
    );
    let output = lampas(
        &capture.registry,
        &[
            "instrumentation",
            &capture_arg,
            "--event",
            &event_arg,
            "--stage",
            "vertex",
            "--vertex",
            "2",
            "--instance",
            "1",
            "--validate",
        ],
    );
    let listing = text(&output.stdout);
    assert!(
        output.status.success(),
        "instrumentation values failed:\nstdout:{listing}\nstderr:{}",
        text(&output.stderr)
    );
    assert!(listing.contains("trace pipeline 0 shader"), "{listing}");
    assert!(
        listing.contains("invocation vertex 2 instance 1"),
        "{listing}"
    );
    let output = lampas(
        &capture.registry,
        &["instrumentation", &capture_arg, "--validate"],
    );
    let listing = text(&output.stdout);
    assert!(
        output.status.success(),
        "instrumentation metrics failed:\nstdout:{listing}\nstderr:{}",
        text(&output.stderr)
    );
    assert!(
        listing.contains(&format!("value event={event_arg} kind=draw-instanced")),
        "{listing}"
    );
    assert!(listing.contains("iaVertices=18"), "{listing}");
    assert!(listing.contains("vsInvocations=18"), "{listing}");
}

#[test]
fn vertex_parity_hardware() {
    assert_exact_parity("vertex", "vertex", 3);
}

#[test]
fn strip_cut_parity_hardware() {
    let Some((d11, d12)) = capture_pair("strip", "strip", 2) else {
        return;
    };
    for instance in 0..2 {
        let left = exported(&d11, instance, false, "d11-strip");
        let right = exported(&d12, instance, false, "d12-strip");
        assert_eq!(left.primitives.len(), 7, "strip expands seven triangles");
        assert_eq!(
            left.primitives, right.primitives,
            "strip instance {instance} primitive corner records must match in order"
        );
        assert_eq!(
            left.unique_vertices(),
            right.unique_vertices(),
            "strip instance {instance} distinct vertices must match byte for byte"
        );
    }
}

#[test]
fn indirect_parity_hardware() {
    let Some((d11, d12)) = capture_pair("indirect", "indirect", 2) else {
        return;
    };
    for instance in 0..2 {
        let left = exported(&d11, instance, false, "d11-indirect");
        let right = exported(&d12, instance, false, "d12-indirect");
        assert_eq!(
            left.primitives.len(),
            3,
            "indirect draw has three triangles"
        );
        assert_eq!(
            left.primitives, right.primitives,
            "indirect instance {instance} primitive corner records must match in order"
        );
        assert_eq!(
            left.unique_vertices(),
            right.unique_vertices(),
            "indirect instance {instance} distinct vertices must match byte for byte"
        );
    }
}

#[test]
fn geometry_parity_hardware() {
    assert_exact_parity("geometry", "geometry", 2);
}

#[test]
fn tessellation_geometry_parity_hardware() {
    let Some((d11, d12)) = capture_pair("tess-geometry", "tess_geometry", 2) else {
        return;
    };
    for instance in 0..2 {
        let left = exported(&d11, instance, false, "d11-tess-geometry");
        let right = exported(&d12, instance, false, "d12-tess-geometry");
        assert_eq!(
            left.vertices.len(),
            384,
            "geometry stage emits 384 vertices"
        );
        assert_eq!(
            left.primitives.len(),
            128,
            "geometry stage emits 128 triangles"
        );
        assert_eq!(
            left.canonical_primitives(),
            right.canonical_primitives(),
            "tessellation geometry instance {instance} triangles must match byte for byte"
        );
        assert_eq!(
            left.unique_vertices(),
            right.unique_vertices(),
            "tessellation geometry instance {instance} vertices must match byte for byte"
        );
    }
}

#[test]
fn tessellation_vertex_parity_hardware() {
    let Some((d11, d12)) = capture_pair("tess", "tess", 2) else {
        return;
    };
    for instance in 0..2 {
        let left = exported(&d11, instance, false, "d11-tess");
        let right = exported(&d12, instance, false, "d12-tess");
        assert_eq!(
            left.primitives.len(),
            128,
            "tessellation emits 128 triangles"
        );
        assert_eq!(
            right.primitives.len(),
            128,
            "tessellation emits 128 triangles"
        );
        assert_eq!(
            left.unique_vertices(),
            right.unique_vertices(),
            "tessellation instance {instance} vertices must match byte for byte"
        );
    }
}

#[test]
fn dxbc_stage_parity_hardware() {
    let Some((d11, d12)) = capture_pair_format("dxbc-geometry", "geometry", 2, true) else {
        return;
    };
    for instance in 0..2 {
        let left = exported(&d11, instance, false, "d11-dxbc-geometry");
        let right = exported(&d12, instance, false, "d12-dxbc-geometry");
        assert_eq!(
            left.canonical_primitives(),
            right.canonical_primitives(),
            "DXBC geometry shader instance {instance} must match Direct3D 11"
        );
        assert_eq!(left.unique_vertices(), right.unique_vertices());
    }
    let Some((d11, d12)) = capture_pair_format("dxbc-tess", "tess", 2, true) else {
        return;
    };
    for instance in 0..2 {
        let left = exported(&d11, instance, false, "d11-dxbc-tess");
        let right = exported(&d12, instance, false, "d12-dxbc-tess");
        assert_eq!(left.primitives.len(), 128);
        assert_eq!(right.primitives.len(), 128);
        assert_eq!(left.unique_vertices(), right.unique_vertices());
    }
    let Some((d11, d12)) = capture_pair_format("dxbc-tess-geometry", "tess_geometry", 2, true)
    else {
        return;
    };
    for instance in 0..2 {
        let left = exported(&d11, instance, false, "d11-dxbc-tess-geometry");
        let right = exported(&d12, instance, false, "d12-dxbc-tess-geometry");
        assert_eq!(left.canonical_primitives(), right.canonical_primitives());
        assert_eq!(left.unique_vertices(), right.unique_vertices());
    }
    let Some((d11, d12)) = capture_pair_format("dxbc-cage", "tess", 1, true) else {
        return;
    };
    let left = exported(&d11, 0, true, "d11-dxbc-cage");
    let right = exported(&d12, 0, true, "d12-dxbc-cage");
    assert_eq!(left.vertices.len(), 16);
    assert_eq!(left.lines, right.lines);
}

#[test]
fn direct3d11_command_list_and_draw_auto_mesh_export_hardware() {
    let command_list = match capture_api_format("command-list", "command_list", 1, true, true) {
        Ok(capture) => capture,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 11 command list mesh hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 11 command list setup failed: {reason}"),
    };
    let d11_out = command_list.directory.path().join("command-list.obj");
    let capture_arg = command_list.capture.to_string_lossy().into_owned();
    let out_arg = d11_out.to_string_lossy().into_owned();
    let event_arg = command_list.event.to_string();
    let output = lampas(
        &command_list.registry,
        &[
            "geometry",
            &capture_arg,
            &event_arg,
            "--instance",
            "0",
            "--out",
            &out_arg,
            "--force",
        ],
    );
    assert!(
        output.status.success(),
        "command list export failed:\nstdout:{}\nstderr:{}",
        text(&output.stdout),
        text(&output.stderr)
    );
    assert!(
        text(&output.stdout).contains("draws=2"),
        "{}",
        text(&output.stdout)
    );
    let obj = std::fs::read_to_string(&d11_out).expect("command list obj");
    let mesh = MeshObj::parse(&obj);
    assert_eq!(mesh.vertices.len(), 12);
    assert_eq!(mesh.primitives.len(), 4);

    let draw_auto = match capture_api_format("draw-auto", "draw_auto", 1, true, true) {
        Ok(capture) => capture,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 11 draw-auto mesh hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 11 draw-auto setup failed: {reason}"),
    };
    let listing_output = lampas(
        &draw_auto.registry,
        &[
            "geometry",
            &draw_auto.capture.to_string_lossy(),
            &draw_auto.event.to_string(),
        ],
    );
    assert!(
        listing_output.status.success(),
        "draw-auto geometry failed:\nstdout:{}\nstderr:{}",
        text(&listing_output.stdout),
        text(&listing_output.stderr)
    );
    assert!(
        text(&listing_output.stdout).contains("draw-auto"),
        "{}",
        text(&listing_output.stdout)
    );
    let auto_mesh = exported(&draw_auto, 0, false, "d11-draw-auto");
    assert_eq!(auto_mesh.vertices.len(), 6);
    assert_eq!(auto_mesh.primitives.len(), 2);
}

#[test]
fn control_cage_parity_hardware() {
    let Some((d11, d12)) = capture_pair("cage", "tess", 1) else {
        return;
    };
    let left = exported(&d11, 0, true, "d11-cage");
    let right = exported(&d12, 0, true, "d12-cage");
    assert_eq!(
        left.vertices.len(),
        16,
        "four patches of four control points"
    );
    assert_eq!(left.primitives.len(), 16, "cage encloses each patch");
    assert_eq!(
        left.lines, right.lines,
        "Direct3D 11 hull output mirror and Direct3D 12 control cage must match byte for byte"
    );
}

fn stage_export_text(capture: &ApiCapture, stage: &str, name: &str) -> String {
    let out = capture.directory.path().join(format!("{name}.obj"));
    let capture_arg = capture.capture.to_string_lossy().into_owned();
    let event_arg = capture.event.to_string();
    let out_arg = out.to_string_lossy().into_owned();
    let output = lampas(
        &capture.registry,
        &[
            "geometry",
            &capture_arg,
            &event_arg,
            "--stage",
            stage,
            "--out",
            &out_arg,
            "--force",
        ],
    );
    assert!(
        output.status.success(),
        "stage {stage} export failed for {name}:\nstdout:{}\nstderr:{}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let obj = std::fs::read_to_string(&out).expect("stage export obj exists");
    assert!(
        obj.contains("v "),
        "stage {stage} export wrote no vertices: {obj}"
    );
    let output = text(&output.stdout);
    assert!(
        output
            .lines()
            .next()
            .is_some_and(|line| line.contains(" obj ")),
        "stage {stage} export misses its obj report: {output}"
    );
    output
}

fn stage_export_is(output: &str, stage: &str) -> bool {
    output.lines().next().is_some_and(|line| {
        line.ends_with(&format!(" {stage}")) || line.contains(&format!("stage={stage}"))
    })
}

fn stage_export_field(output: &str, field: &str) -> u64 {
    output
        .lines()
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .find_map(|token| token.strip_prefix(&format!("{field}=")))
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("stage export misses {field}: {output}"))
}

fn geometry_stage_names(output: &str) -> Vec<&str> {
    output
        .lines()
        .filter_map(|line| {
            let mut tokens = line.split_whitespace();
            (tokens.next()? == "stage").then(|| tokens.next())?
        })
        .collect()
}

#[test]
fn stage_columns_and_per_stage_export_hardware() {
    let Some((d11, d12)) = capture_pair("stage-tess", "tess", 1) else {
        return;
    };
    for (label, capture) in [("d3d11", &d11), ("d3d12", &d12)] {
        let capture_arg = capture.capture.to_string_lossy().into_owned();
        let event_arg = capture.event.to_string();
        if label == "d3d12" {
            let listing = lampas(&capture.registry, &["geometry", &capture_arg, &event_arg]);
            assert!(
                listing.status.success(),
                "geometry stage columns failed for {label}:\nstdout:{}\nstderr:{}",
                text(&listing.stdout),
                text(&listing.stderr)
            );
            let listing = text(&listing.stdout);
            for expected in [
                "stage vertex inputs=",
                "stage tessellation-control inputs=",
                "stage tessellation-evaluation inputs=",
                "stageColumn vertex output",
                "stageColumn tessellation-control output",
                "stageColumn tessellation-evaluation output",
                "builtin=Position",
            ] {
                assert!(
                    listing.contains(expected),
                    "{label} geometry stage columns miss {expected:?}:\n{listing}"
                );
            }
            assert_eq!(
                geometry_stage_names(&listing),
                vec!["vertex", "tessellation-control", "tessellation-evaluation"],
                "{label} tess pipeline stages:\n{listing}"
            );
        }
        let cage = stage_export_text(capture, "tessellation-control", &format!("{label}-cage"));
        assert!(stage_export_is(&cage, "tessellation-control"), "{cage}");
        assert_eq!(stage_export_field(&cage, "vertices"), 16, "{cage}");
        assert_eq!(stage_export_field(&cage, "primitives"), 16, "{cage}");
        assert_eq!(
            geometry_stage_names(&cage),
            vec!["vertex", "tessellation-control", "tessellation-evaluation"],
            "{label} stage export stages: {cage}"
        );
        let vertex = stage_export_text(capture, "vertex", &format!("{label}-vertex"));
        assert!(stage_export_is(&vertex, "vertex"), "{vertex}");
        assert_eq!(
            stage_export_field(&vertex, "vertices"),
            16,
            "{label} vertex stage export: {vertex}"
        );
        let evaluation =
            stage_export_text(capture, "tessellation-evaluation", &format!("{label}-tes"));
        assert!(
            stage_export_is(&evaluation, "tessellation-evaluation"),
            "{evaluation}"
        );
        assert!(
            stage_export_field(&evaluation, "primitives") > 0,
            "{label} evaluation stage export: {evaluation}"
        );
        let cage_alias = exported(capture, 0, true, &format!("{label}-cage-alias"));
        let cage_explicit =
            stage_export_text(capture, "tessellation-control", &format!("{label}-cage-2"));
        assert_eq!(
            stage_export_field(&cage_explicit, "vertices"),
            cage_alias.vertices.len() as u64,
            "{label} explicit cage export: {cage_explicit}"
        );
        let mesh = lampas(
            &capture.registry,
            &[
                "geometry",
                &capture_arg,
                &event_arg,
                "--stage",
                "mesh",
                "--out",
                &capture
                    .directory
                    .path()
                    .join("bad-mesh.obj")
                    .to_string_lossy(),
                "--force",
            ],
        );
        assert!(
            !mesh.status.success(),
            "{label} mesh stage unexpectedly succeeded"
        );
        assert!(
            text(&mesh.stderr).contains("mesh shader stage"),
            "{label} unsupported mesh stage message: {}",
            text(&mesh.stderr)
        );
    }

    let Some((d11, d12)) = capture_pair("stage-geometry", "tess_geometry", 1) else {
        return;
    };
    for (label, capture) in [("d3d11", &d11), ("d3d12", &d12)] {
        let capture_arg = capture.capture.to_string_lossy().into_owned();
        let event_arg = capture.event.to_string();
        if label == "d3d12" {
            let listing = lampas(&capture.registry, &["geometry", &capture_arg, &event_arg]);
            assert!(
                listing.status.success(),
                "geometry stages failed for {label}:\nstdout:{}\nstderr:{}",
                text(&listing.stdout),
                text(&listing.stderr)
            );
            let listing = text(&listing.stdout);
            assert_eq!(
                geometry_stage_names(&listing),
                vec![
                    "vertex",
                    "tessellation-control",
                    "tessellation-evaluation",
                    "geometry"
                ],
                "{label} tessellation geometry stages:\n{listing}"
            );
        }
        let vertex = stage_export_text(capture, "vertex", &format!("{label}-geom-vertex"));
        assert!(stage_export_is(&vertex, "vertex"), "{vertex}");
        assert_eq!(
            geometry_stage_names(&vertex),
            vec![
                "vertex",
                "tessellation-control",
                "tessellation-evaluation",
                "geometry"
            ],
            "{label} tessellation geometry export stages: {vertex}"
        );
        let control = stage_export_text(
            capture,
            "tessellation-control",
            &format!("{label}-geom-tesc"),
        );
        assert!(
            stage_export_is(&control, "tessellation-control"),
            "{control}"
        );
        let evaluation = stage_export_text(
            capture,
            "tessellation-evaluation",
            &format!("{label}-geom-tese"),
        );
        assert!(
            stage_export_is(&evaluation, "tessellation-evaluation"),
            "{evaluation}"
        );
        assert!(
            stage_export_field(&evaluation, "primitives") > 0,
            "{label} evaluation stage export: {evaluation}"
        );
        let geometry = stage_export_text(capture, "geometry", &format!("{label}-geom-gs"));
        assert!(stage_export_is(&geometry, "geometry"), "{geometry}");
        assert!(
            stage_export_field(&geometry, "primitives") > 0,
            "{label} geometry stage export: {geometry}"
        );
        let default = exported(capture, 0, false, &format!("{label}-geom-default"));
        assert_eq!(
            stage_export_field(&geometry, "vertices"),
            default.vertices.len() as u64,
            "{label} geometry export matches default: {geometry}"
        );
    }
}

#[test]
fn direct3d12_generic_program_mesh_parity_hardware() {
    for mode in ["vertex", "geometry", "tess", "tess_geometry"] {
        let pipeline =
            match capture_api_format(&format!("generic-pipeline-{mode}"), mode, 2, false, false) {
                Ok(capture) => capture,
                Err(reason) if skip_reason(&reason) => {
                    eprintln!("skipping Direct3D 12 generic program hardware test: {reason}");
                    return;
                }
                Err(reason) => panic!("Direct3D 12 pipeline setup failed: {reason}"),
            };
        let generic_mode = format!("generic_{mode}");
        let generic = match capture_api_format(
            &format!("generic-program-{mode}"),
            &generic_mode,
            2,
            false,
            false,
        ) {
            Ok(capture) => capture,
            Err(reason) if skip_reason(&reason) => {
                eprintln!("skipping Direct3D 12 generic program hardware test: {reason}");
                return;
            }
            Err(reason) => panic!("Direct3D 12 generic program setup failed: {reason}"),
        };
        for instance in 0..2 {
            let left = exported(&pipeline, instance, false, &format!("pipeline-{mode}"));
            let right = exported(&generic, instance, false, &format!("generic-{mode}"));
            match mode {
                "vertex" => assert_eq!(
                    left.lines, right.lines,
                    "generic program {mode} instance {instance} OBJ body must match the pipeline"
                ),
                "tess" => {
                    assert_eq!(left.primitives.len(), 128);
                    assert_eq!(right.primitives.len(), 128);
                    assert_eq!(
                        left.unique_vertices(),
                        right.unique_vertices(),
                        "generic program {mode} instance {instance} vertices must match the pipeline"
                    );
                }
                _ => {
                    assert_eq!(
                        left.canonical_primitives(),
                        right.canonical_primitives(),
                        "generic program {mode} instance {instance} triangles must match the pipeline"
                    );
                    assert_eq!(
                        left.unique_vertices(),
                        right.unique_vertices(),
                        "generic program {mode} instance {instance} vertices must match the pipeline"
                    );
                }
            }
        }
    }
    let pipeline = match capture_api_format("generic-pipeline-cage", "tess", 2, false, false) {
        Ok(capture) => capture,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 12 generic program cage hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 pipeline cage setup failed: {reason}"),
    };
    let generic = match capture_api_format("generic-program-cage", "generic_cage", 2, false, false)
    {
        Ok(capture) => capture,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 12 generic program cage hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 12 generic program cage setup failed: {reason}"),
    };
    let mut cages = Vec::new();
    for instance in 0..2 {
        let left = exported(&pipeline, instance, true, "pipeline-cage");
        let right = exported(&generic, instance, true, "generic-cage");
        assert_eq!(
            left.lines, right.lines,
            "generic program control cage instance {instance} must match the pipeline"
        );
        assert_eq!(right.vertices.len(), 16);
        assert_eq!(right.primitives.len(), 16);
        cages.push(right.lines);
    }
    assert_ne!(
        cages[0], cages[1],
        "instanced cage must honor SV_InstanceID"
    );
}

#[test]
fn direct3d11_user_defined_annotation_markers_hardware() {
    let capture = match capture_api_format("markers", "markers", 1, true, true) {
        Ok(capture) => capture,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 11 annotation hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 11 annotation setup failed: {reason}"),
    };
    let capture_arg = capture.capture.to_string_lossy().into_owned();
    let events = lampas(&capture.registry, &["events", &capture_arg]);
    let listing = text(&events.stdout);
    assert!(
        events.status.success(),
        "annotation events failed:\nstdout:{listing}\nstderr:{}",
        text(&events.stderr)
    );
    for expected in [
        "begin-event \"frame pass\" 0",
        "marker \"before draw\" 0",
        "marker \"after draw\" 0",
        "end-event",
        "draw-instanced",
    ] {
        assert!(
            listing.contains(expected),
            "missing {expected:?} in:\n{listing}"
        );
    }
    let draws = lampas(&capture.registry, &["events", &capture_arg, "--draws"]);
    let drawing = text(&draws.stdout);
    assert!(draws.status.success(), "{drawing}");
    assert!(drawing.contains("draw-instanced"), "{drawing}");
    assert!(!drawing.contains("begin-event"), "{drawing}");
    let replay = lampas(&capture.registry, &["replay", &capture_arg, "--validate"]);
    let outcome = text(&replay.stdout) + &text(&replay.stderr);
    assert!(
        replay.status.success(),
        "annotation replay failed:\n{outcome}"
    );
}

#[test]
fn direct3d11_command_list_instanced_cage_hardware() {
    let tess = match capture_api_format("tess-instanced", "tess", 2, true, true) {
        Ok(capture) => capture,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping Direct3D 11 instanced cage hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 11 instanced cage setup failed: {reason}"),
    };
    let command_list =
        match capture_api_format("command-list-tess", "command_list_tess", 2, true, true) {
            Ok(capture) => capture,
            Err(reason) if skip_reason(&reason) => {
                eprintln!("skipping Direct3D 11 command list cage hardware test: {reason}");
                return;
            }
            Err(reason) => panic!("Direct3D 11 command list cage setup failed: {reason}"),
        };
    let mut cages = Vec::new();
    for instance in 0..2 {
        let left_cage = exported(&tess, instance, true, "d11-tess-cage");
        let right_cage = exported(&command_list, instance, true, "d11-command-list-cage");
        assert_eq!(left_cage.vertices.len(), 16);
        assert_eq!(left_cage.primitives.len(), 16);
        assert_eq!(
            left_cage.lines, right_cage.lines,
            "command list control cage instance {instance} must match the direct draw"
        );
        cages.push(right_cage.lines);
        let left_mesh = exported(&tess, instance, false, "d11-tess-mesh");
        let right_mesh = exported(&command_list, instance, false, "d11-command-list-mesh");
        assert_eq!(
            left_mesh.canonical_primitives(),
            right_mesh.canonical_primitives(),
            "command list tessellation instance {instance} must match the direct draw"
        );
        assert_eq!(left_mesh.unique_vertices(), right_mesh.unique_vertices());
    }
    assert_ne!(
        cages[0], cages[1],
        "instanced cage must honor SV_InstanceID"
    );
}
