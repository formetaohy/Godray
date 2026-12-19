#![cfg(target_os = "windows")]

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
            "lampas-d3d-mesh-hardware-{name}-{}-{sequence}",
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

fn compile_shader(
    directory: &Path,
    source: &str,
    target: &str,
    output_name: &str,
    defines: &[&str],
) -> Result<(), String> {
    compile_shader_entry(directory, source, target, "main", output_name, defines)
}

fn compile_shader_entry(
    directory: &Path,
    source: &str,
    target: &str,
    entry: &str,
    output_name: &str,
    defines: &[&str],
) -> Result<(), String> {
    let Some(dxc) = dxc() else {
        return Err("dxc is not installed".to_owned());
    };
    let output = directory.join(output_name);
    let mut command = Command::new(dxc);
    command
        .arg("-T")
        .arg(target)
        .arg("-E")
        .arg(entry)
        .arg(source)
        .arg("-Fo")
        .arg(&output);
    for define in defines {
        command.arg("-D").arg(define);
    }
    let status = command.output().unwrap();
    if !status.status.success() {
        return Err(format!("dxc failed: {}", text(&status.stderr)));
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

fn launch_probe_with_apis(
    registry: &Path,
    name: &str,
    directory: &Path,
    mode: &str,
    apis: Option<&str>,
) -> Result<Target, String> {
    let probe = env!("CARGO_BIN_EXE_lampas_d3d_mesh_probe");
    let mut arguments = vec!["launch", "--name", name];
    if let Some(apis) = apis {
        arguments.push("--apis");
        arguments.push(apis);
    }
    arguments.push("--");
    arguments.push(probe);
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(&arguments)
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER_DIR", directory)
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
    Ok(Target {
        registry: registry.to_path_buf(),
        name: name.to_owned(),
    })
}

fn launch_probe(
    registry: &Path,
    name: &str,
    directory: &Path,
    mode: &str,
) -> Result<Target, String> {
    launch_probe_with_apis(registry, name, directory, mode, Some("direct3d"))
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
            "30",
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
        || error.contains("mesh_shader unsupported")
        || error.contains("generic program unsupported")
        || error.contains("device:")
        || error.contains("dxcompiler")
}

fn dispatch_mesh_event(capture: &lampas_direct3d::file::Capture, frame: u32) -> u32 {
    let entry = capture.frames.get(&frame).expect("frame one exists");
    for (index, command) in entry.commands().enumerate() {
        if matches!(
            command,
            lampas_model::direct3d::Command::DispatchMesh { .. }
        ) {
            return index as u32 + 1;
        }
    }
    panic!("the capture holds no DispatchMesh event");
}

fn first_frame(capture: &lampas_direct3d::file::Capture) -> u32 {
    capture
        .frame_indices()
        .into_iter()
        .next()
        .expect("the capture holds at least one frame")
}

fn verify_history(registry: &Path, capture_path: &Path, _directory: &Path) {
    let frame = {
        let capture = lampas_direct3d::file::Capture::load(
            capture_path,
            lampas_format::Verification::Complete,
        )
        .unwrap_or_else(|error| panic!("capture load: {error}"));
        let frame = first_frame(&capture);
        let _ = dispatch_mesh_event(&capture, frame);
        frame
    };
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let frame_arg = frame.to_string();
    let output = lampas(
        registry,
        &["history", &capture_arg, "32", "32", "--frame", &frame_arg],
    );
    let text = text(&output.stdout) + &text(&output.stderr);
    assert!(output.status.success(), "history failed:\n{text}");
    assert!(
        text.contains("variants=(depthTestDisabled=wrote)")
            && text.contains("blockedBy=depth test"),
        "state object history did not classify depth test obstacles:\n{text}"
    );
}

fn verify_direct(registry: &Path, capture_path: &Path, directory: &Path) {
    let capture =
        lampas_direct3d::file::Capture::load(capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("capture load: {error}"));
    let frame = first_frame(&capture);
    let event = dispatch_mesh_event(&capture, frame);
    let extraction = lampas_direct3d::windows::mesh_shader_capture(&capture, frame, event, true)
        .unwrap_or_else(|error| panic!("mesh shader extraction failed: {error}"));
    assert_eq!(extraction.meshlets, 2, "two meshlets were dispatched");
    let layout = &extraction.plan.mesh_instrumented.layout;
    assert_eq!(layout.max_vertices, 3, "max_vertices=3");
    assert_eq!(layout.max_primitives, 1, "max_primitives=1");
    let geometry = lampas_frame::dxmesh::decode_mesh_mirror(layout, &extraction.bytes, 2)
        .expect("mesh bytes decode");
    assert_eq!(geometry.meshlets.len(), 2);
    let position_index = geometry
        .vertex_columns
        .iter()
        .position(|column| column.built_in.as_deref() == Some("Position"))
        .expect("position column");
    let color_index = geometry
        .vertex_columns
        .iter()
        .position(|column| column.name.contains("COLOR"))
        .expect("color column");
    let f32_of = |value: f64| -> f32 { value as f32 };
    for meshlet in &geometry.meshlets {
        assert_eq!(meshlet.vertex_count, 3, "meshlet emits three vertices");
        assert_eq!(meshlet.primitive_count, 1, "meshlet emits one triangle");
        assert_eq!(meshlet.primitives[0].indices, vec![0, 1, 2]);
        for vertex in &meshlet.vertices {
            let meshlet_id = meshlet.meshlet as f32;
            let vertex_id = vertex.vertex as f32;
            let base = [
                meshlet_id * 0.25,
                meshlet_id * -0.5,
                meshlet_id * 1.5 + 0.125,
            ];
            let corner = [
                vertex_id * 0.5 + 0.0625,
                vertex_id * -0.25 + 0.03125,
                vertex_id + 1.0,
            ];
            let expected = [
                base[0] + corner[0],
                base[1] + corner[1],
                base[2] + corner[2],
                1.0,
            ];
            let position = vertex.values[position_index];
            for component in 0..4 {
                assert_eq!(
                    f32_of(position[component]).to_bits(),
                    expected[component].to_bits(),
                    "position bits mismatch meshlet {} vertex {} component {}",
                    meshlet.meshlet,
                    vertex.vertex,
                    component
                );
            }
            let color = vertex.values[color_index];
            let index = meshlet_id * 3.0 + vertex_id;
            let expected_color = [
                index * 0.125 + 0.5,
                vertex_id * 0.3 + 0.1,
                meshlet_id * 0.7 + 0.05,
                1.0,
            ];
            for component in 0..4 {
                assert_eq!(
                    f32_of(color[component]).to_bits(),
                    expected_color[component].to_bits(),
                    "color bits mismatch meshlet {} vertex {} component {}",
                    meshlet.meshlet,
                    vertex.vertex,
                    component
                );
            }
        }
    }
    let export = lampas_frame::dxmesh::decode_mesh_mirror_obj(layout, &extraction.bytes, 2)
        .expect("obj decode")
        .expect("position output exists");
    assert_eq!(
        export.position.len(),
        6,
        "two triangles export six vertices"
    );
    assert_eq!(
        export.primitive.len(),
        2,
        "two triangles export two primitives"
    );
    let obj_path = directory.join("export.obj");
    export_obj_via_cli(registry, capture_path, frame, event, &obj_path);
    let obj = std::fs::read_to_string(&obj_path).expect("obj exists");
    let vertices: Vec<&str> = obj.lines().filter(|line| line.starts_with("v ")).collect();
    let faces: Vec<&str> = obj.lines().filter(|line| line.starts_with("f ")).collect();
    assert_eq!(vertices.len(), 6, "cli obj exports six vertices");
    assert_eq!(faces.len(), 2, "cli obj exports two faces");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let frame_arg = frame.to_string();
    let event_arg = event.to_string();
    let stage_out = directory.join("mesh-stage.obj");
    let stage_arg = stage_out.to_string_lossy().into_owned();
    let staged = lampas(
        registry,
        &[
            "geometry",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "mesh",
            "--out",
            &stage_arg,
            "--force",
            "--json",
        ],
    );
    assert!(
        staged.status.success(),
        "mesh stage export failed:\nstdout:{}\nstderr:{}",
        text(&staged.stdout),
        text(&staged.stderr)
    );
    let staged: serde_json::Value = serde_json::from_slice(&staged.stdout).unwrap();
    assert_eq!(staged["export"]["stage"], "mesh");
    assert_eq!(staged["export"]["meshlets"], 2);
    let stages = staged["stages"]
        .as_array()
        .unwrap_or_else(|| panic!("mesh stages array: {staged}"));
    assert_eq!(stages.len(), 1, "mesh pipeline stages: {staged}");
    assert_eq!(stages[0]["stage"], "mesh");
    assert!(
        stages[0]["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|column| column["builtin"] == "Position"),
        "mesh stage outputs: {staged}"
    );
}

fn verify_task(_registry: &Path, capture_path: &Path, _directory: &Path) {
    let capture =
        lampas_direct3d::file::Capture::load(capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("capture load: {error}"));
    let frame = first_frame(&capture);
    let event = dispatch_mesh_event(&capture, frame);
    let extraction = lampas_direct3d::windows::mesh_shader_capture(&capture, frame, event, true)
        .unwrap_or_else(|error| panic!("task mesh extraction failed: {error}"));
    assert!(
        extraction.plan.has_task,
        "amplification pipeline has a task shader"
    );
    assert_eq!(
        extraction.plan.segments,
        vec![[2, 1, 1]],
        "probe dispatches two amplification groups"
    );
    assert!(
        extraction.meshlets >= 2,
        "amplification mirror counted {} meshlets",
        extraction.meshlets
    );
}

fn execute_indirect_event(capture: &lampas_direct3d::file::Capture, frame: u32) -> u32 {
    let entry = capture.frames.get(&frame).expect("frame one exists");
    for (index, command) in entry.commands().enumerate() {
        if matches!(
            command,
            lampas_model::direct3d::Command::ExecuteIndirect { .. }
        ) {
            return index as u32 + 1;
        }
    }
    panic!("the capture holds no ExecuteIndirect event");
}

fn verify_indirect(registry: &Path, capture_path: &Path, directory: &Path) {
    let capture =
        lampas_direct3d::file::Capture::load(capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("capture load: {error}"));
    let frame = first_frame(&capture);
    let event = execute_indirect_event(&capture, frame);
    let extraction = lampas_direct3d::windows::mesh_shader_capture(&capture, frame, event, true)
        .unwrap_or_else(|error| panic!("indirect mesh extraction failed: {error}"));
    assert!(extraction.plan.indirect, "indirect dispatch is indirect");
    assert_eq!(
        extraction.plan.segments,
        vec![[2, 1, 1], [1, 1, 1]],
        "indirect argument buffer holds two dispatch segments"
    );
    assert_eq!(
        extraction.meshlets, 3,
        "indirect dispatch allocated three meshlets"
    );
    let layout = &extraction.plan.mesh_instrumented.layout;
    let geometry = lampas_frame::dxmesh::decode_mesh_mirror(layout, &extraction.bytes, 3)
        .expect("mesh bytes decode");
    assert_eq!(geometry.meshlets.len(), 3);
    let position_index = geometry
        .vertex_columns
        .iter()
        .position(|column| column.built_in.as_deref() == Some("Position"))
        .expect("position column");
    let color_index = geometry
        .vertex_columns
        .iter()
        .position(|column| column.name.contains("COLOR"))
        .expect("color column");
    let f32_of = |value: f64| -> f32 { value as f32 };
    let mut meshlet_ids: Vec<u32> = Vec::new();
    for meshlet in &geometry.meshlets {
        assert_eq!(meshlet.vertex_count, 3, "meshlet emits three vertices");
        assert_eq!(meshlet.primitive_count, 1, "meshlet emits one triangle");
        assert_eq!(meshlet.primitives[0].indices, vec![0, 1, 2]);
        let color0 = meshlet.vertices[0].values[color_index];
        let meshlet_id = ((f32_of(color0[0]) - 0.5) / 0.125 / 3.0).round() as u32;
        meshlet_ids.push(meshlet_id);
        for vertex in &meshlet.vertices {
            let id = meshlet_id as f32;
            let vertex_id = vertex.vertex as f32;
            let base = [id * 0.25, id * -0.5, id * 1.5 + 0.125];
            let corner = [
                vertex_id * 0.5 + 0.0625,
                vertex_id * -0.25 + 0.03125,
                vertex_id + 1.0,
            ];
            let expected = [
                base[0] + corner[0],
                base[1] + corner[1],
                base[2] + corner[2],
                1.0,
            ];
            let position = vertex.values[position_index];
            for component in 0..4 {
                assert_eq!(
                    f32_of(position[component]).to_bits(),
                    expected[component].to_bits(),
                    "position bits mismatch meshlet id {meshlet_id} vertex {} component {component}",
                    vertex.vertex
                );
            }
            let color = vertex.values[color_index];
            let index = id * 3.0 + vertex_id;
            let expected_color = [
                index * 0.125 + 0.5,
                vertex_id * 0.3 + 0.1,
                id * 0.7 + 0.05,
                1.0,
            ];
            for component in 0..4 {
                assert_eq!(
                    f32_of(color[component]).to_bits(),
                    expected_color[component].to_bits(),
                    "color bits mismatch meshlet id {meshlet_id} vertex {} component {component}",
                    vertex.vertex
                );
            }
        }
    }
    meshlet_ids.sort_unstable();
    assert_eq!(
        meshlet_ids,
        vec![0, 0, 1],
        "indirect dispatch spans two segments: two meshlets of id 0, one of id 1"
    );
    let export = lampas_frame::dxmesh::decode_mesh_mirror_obj(layout, &extraction.bytes, 3)
        .expect("obj decode")
        .expect("position output exists");
    assert_eq!(
        export.position.len(),
        9,
        "three triangles export nine vertices"
    );
    assert_eq!(
        export.primitive.len(),
        3,
        "three triangles export three primitives"
    );
    let obj_path = directory.join("export.obj");
    export_obj_via_cli(registry, capture_path, frame, event, &obj_path);
    let obj = std::fs::read_to_string(&obj_path).expect("obj exists");
    let vertices: Vec<&str> = obj.lines().filter(|line| line.starts_with("v ")).collect();
    let faces: Vec<&str> = obj.lines().filter(|line| line.starts_with("f ")).collect();
    assert_eq!(vertices.len(), 9, "cli obj exports nine vertices");
    assert_eq!(faces.len(), 3, "cli obj exports three faces");
}

fn export_obj_via_cli(registry: &Path, capture_path: &Path, frame: u32, event: u32, out: &Path) {
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let out_arg = out.to_string_lossy().into_owned();
    let frame_arg = frame.to_string();
    let event_arg = event.to_string();
    let output = lampas(
        registry,
        &[
            "geometry",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--out",
            &out_arg,
            "--force",
        ],
    );
    assert!(
        output.status.success(),
        "geometry export failed:\nstdout:{}\nstderr:{}",
        text(&output.stdout),
        text(&output.stderr)
    );
}

fn run_probe(mode: &str, verify: fn(&Path, &Path, &Path)) {
    let directory = TempDir::new(mode);
    let generic = mode.starts_with("generic");
    let history = mode == "generic_history";
    let task_present =
        mode.starts_with("task") || mode.starts_with("indirect_task") || mode == "generic_task";
    let mesh_defines: Vec<&str> = if generic {
        if task_present {
            vec!["MESH_ENTRY=MeshMain", "WITH_PAYLOAD"]
        } else if history {
            vec!["MESH_ENTRY=MeshMain", "HISTORY_PROBE"]
        } else {
            vec!["MESH_ENTRY=MeshMain"]
        }
    } else if task_present {
        vec!["WITH_PAYLOAD"]
    } else {
        Vec::new()
    };
    if compile_shader_entry(
        directory.path(),
        "tests/fixtures/d3d_mesh_probe.ms.hlsl",
        if generic { "ms_6_8" } else { "ms_6_5" },
        if generic { "MeshMain" } else { "main" },
        "mesh.cso",
        &mesh_defines,
    )
    .is_err()
    {
        eprintln!("skipping d3d mesh {mode} hardware test: mesh compilation failed");
        return;
    }
    if history
        && compile_shader_entry(
            directory.path(),
            "tests/fixtures/d3d_mesh_probe_history.ps.hlsl",
            "ps_6_8",
            "PSMain",
            "ps.cso",
            &[],
        )
        .is_err()
    {
        eprintln!("skipping d3d mesh history hardware test: pixel shader compilation failed");
        return;
    }
    if task_present
        && compile_shader_entry(
            directory.path(),
            "tests/fixtures/d3d_mesh_probe.as.hlsl",
            if generic { "as_6_8" } else { "as_6_5" },
            if generic { "TaskMain" } else { "main" },
            "task.cso",
            if generic {
                &["TASK_ENTRY=TaskMain"]
            } else {
                &[]
            },
        )
        .is_err()
    {
        eprintln!("skipping d3d mesh {mode} hardware test: amplification compile failed");
        return;
    }
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let name = format!("d3d-probe-{mode}");
    let target = match launch_probe(&registry, &name, directory.path(), mode) {
        Ok(target) => target,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping d3d mesh {mode} hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("launch failed: {reason}"),
    };
    wait_alive(&registry, &name);
    let capture = directory.path().join(format!("{mode}.lcap"));
    match capture_frame(&registry, &name, &capture) {
        Ok(()) => {}
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping d3d mesh {mode} hardware test: {reason}");
            drop(target);
            return;
        }
        Err(reason) => {
            drop(target);
            panic!("capture failed: {reason}");
        }
    }
    assert!(capture.is_file(), "capture file exists");
    verify(&registry, &capture, directory.path());
    drop(target);
}

#[test]
fn mesh_direct_hardware() {
    run_probe("direct", verify_direct);
}

#[test]
fn mesh_generic_hardware() {
    run_probe("generic", verify_direct);
}

#[test]
fn mesh_task_hardware() {
    run_probe("task", verify_task);
}

#[test]
fn mesh_generic_task_hardware() {
    run_probe("generic_task", verify_task);
}
#[test]
fn mesh_generic_history_hardware() {
    run_probe("generic_history", verify_history);
}

#[test]
fn mesh_indirect_hardware() {
    run_probe("indirect", verify_indirect);
}

fn verify_indirect_task(_registry: &Path, capture_path: &Path, _directory: &Path) {
    let capture =
        lampas_direct3d::file::Capture::load(capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("capture load: {error}"));
    let frame = first_frame(&capture);
    let event = execute_indirect_event(&capture, frame);
    let extraction = lampas_direct3d::windows::mesh_shader_capture(&capture, frame, event, true)
        .unwrap_or_else(|error| panic!("indirect task mesh extraction failed: {error}"));
    assert!(extraction.plan.has_task, "the pipeline has a task shader");
    assert!(extraction.plan.indirect, "the dispatch is indirect");
    assert_eq!(
        extraction.plan.segments,
        vec![[2u32, 1, 1], [1, 1, 1]],
        "indirect argument buffer holds two amplification segments"
    );
    assert_eq!(
        extraction.meshlets, 6,
        "three amplification groups across two segments dispatch two meshlets each"
    );
    let layout = &extraction.plan.mesh_instrumented.layout;
    let geometry = lampas_frame::dxmesh::decode_mesh_mirror(layout, &extraction.bytes, 6)
        .expect("mesh bytes decode");
    assert_eq!(geometry.meshlets.len(), 6, "six meshlets decoded");
    for meshlet in &geometry.meshlets {
        assert_eq!(meshlet.vertex_count, 3, "meshlet emits three vertices");
        assert_eq!(meshlet.primitive_count, 1, "meshlet emits one triangle");
    }
}

#[test]
fn mesh_indirect_task_hardware() {
    run_probe("indirect_task", verify_indirect_task);
}

fn verify_indirect_count(registry: &Path, capture_path: &Path, directory: &Path) {
    let capture =
        lampas_direct3d::file::Capture::load(capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("capture load: {error}"));
    let frame = first_frame(&capture);
    let event = execute_indirect_event(&capture, frame);
    let extraction = lampas_direct3d::windows::mesh_shader_capture(&capture, frame, event, true)
        .unwrap_or_else(|error| panic!("indirect count mesh extraction failed: {error}"));
    assert!(extraction.plan.indirect, "the dispatch is indirect");
    assert_eq!(
        extraction.plan.segments,
        vec![[2u32, 1, 1]],
        "count buffer clamps the dispatch to the first segment"
    );
    assert_eq!(
        extraction.meshlets, 2,
        "count buffer dispatch allocates two meshlets"
    );
    let layout = &extraction.plan.mesh_instrumented.layout;
    let geometry = lampas_frame::dxmesh::decode_mesh_mirror(layout, &extraction.bytes, 2)
        .expect("mesh bytes decode");
    assert_eq!(geometry.meshlets.len(), 2);
    let position_index = geometry
        .vertex_columns
        .iter()
        .position(|column| column.built_in.as_deref() == Some("Position"))
        .expect("position column");
    let color_index = geometry
        .vertex_columns
        .iter()
        .position(|column| column.name.contains("COLOR"))
        .expect("color column");
    let f32_of = |value: f64| -> f32 { value as f32 };
    let mut meshlet_ids: Vec<u32> = Vec::new();
    for meshlet in &geometry.meshlets {
        assert_eq!(meshlet.vertex_count, 3, "meshlet emits three vertices");
        assert_eq!(meshlet.primitive_count, 1, "meshlet emits one triangle");
        assert_eq!(meshlet.primitives[0].indices, vec![0, 1, 2]);
        let color0 = meshlet.vertices[0].values[color_index];
        let meshlet_id = ((f32_of(color0[0]) - 0.5) / 0.125 / 3.0).round() as u32;
        meshlet_ids.push(meshlet_id);
        for vertex in &meshlet.vertices {
            let id = meshlet_id as f32;
            let vertex_id = vertex.vertex as f32;
            let base = [id * 0.25, id * -0.5, id * 1.5 + 0.125];
            let corner = [
                vertex_id * 0.5 + 0.0625,
                vertex_id * -0.25 + 0.03125,
                vertex_id + 1.0,
            ];
            let expected = [
                base[0] + corner[0],
                base[1] + corner[1],
                base[2] + corner[2],
                1.0,
            ];
            let position = vertex.values[position_index];
            for component in 0..4 {
                assert_eq!(
                    f32_of(position[component]).to_bits(),
                    expected[component].to_bits(),
                    "position bits mismatch meshlet id {meshlet_id} vertex {} component {component}",
                    vertex.vertex
                );
            }
            let color = vertex.values[color_index];
            let index = id * 3.0 + vertex_id;
            let expected_color = [
                index * 0.125 + 0.5,
                vertex_id * 0.3 + 0.1,
                id * 0.7 + 0.05,
                1.0,
            ];
            for component in 0..4 {
                assert_eq!(
                    f32_of(color[component]).to_bits(),
                    expected_color[component].to_bits(),
                    "color bits mismatch meshlet id {meshlet_id} vertex {} component {component}",
                    vertex.vertex
                );
            }
        }
    }
    meshlet_ids.sort_unstable();
    assert_eq!(
        meshlet_ids,
        vec![0, 1],
        "count buffer dispatch spans only the first segment meshlet ids"
    );
    let export = lampas_frame::dxmesh::decode_mesh_mirror_obj(layout, &extraction.bytes, 2)
        .expect("obj decode")
        .expect("position output exists");
    assert_eq!(
        export.position.len(),
        6,
        "two triangles export six vertices"
    );
    assert_eq!(
        export.primitive.len(),
        2,
        "two triangles export two primitives"
    );
    let obj_path = directory.join("export.obj");
    export_obj_via_cli(registry, capture_path, frame, event, &obj_path);
    let obj = std::fs::read_to_string(&obj_path).expect("obj exists");
    let vertices: Vec<&str> = obj.lines().filter(|line| line.starts_with("v ")).collect();
    let faces: Vec<&str> = obj.lines().filter(|line| line.starts_with("f ")).collect();
    assert_eq!(vertices.len(), 6, "cli obj exports six vertices");
    assert_eq!(faces.len(), 2, "cli obj exports two faces");
}

#[test]
fn mesh_indirect_count_hardware() {
    run_probe("indirect_count", verify_indirect_count);
}

fn verify_indirect_zero(_registry: &Path, capture_path: &Path, _directory: &Path) {
    let capture =
        lampas_direct3d::file::Capture::load(capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("capture load: {error}"));
    let frame = first_frame(&capture);
    let event = execute_indirect_event(&capture, frame);
    let extraction = lampas_direct3d::windows::mesh_shader_capture(&capture, frame, event, true)
        .unwrap_or_else(|error| panic!("indirect zero mesh extraction failed: {error}"));
    assert!(extraction.plan.indirect, "the dispatch is indirect");
    assert_eq!(
        extraction.plan.segments,
        vec![[2u32, 1, 1], [0, 0, 0], [1, 1, 1]],
        "indirect argument buffer holds a zero-dispatch middle segment"
    );
    assert_eq!(
        extraction.meshlets, 3,
        "zero-dispatch segment contributes no meshlets"
    );
    let layout = &extraction.plan.mesh_instrumented.layout;
    let geometry = lampas_frame::dxmesh::decode_mesh_mirror(layout, &extraction.bytes, 3)
        .expect("mesh bytes decode");
    assert_eq!(geometry.meshlets.len(), 3, "three meshlets decoded");
    let color_index = geometry
        .vertex_columns
        .iter()
        .position(|column| column.name.contains("COLOR"))
        .expect("color column");
    let f32_of = |value: f64| -> f32 { value as f32 };
    let mut meshlet_ids: Vec<u32> = Vec::new();
    for meshlet in &geometry.meshlets {
        assert_eq!(meshlet.vertex_count, 3, "meshlet emits three vertices");
        assert_eq!(meshlet.primitive_count, 1, "meshlet emits one triangle");
        assert_eq!(meshlet.primitives[0].indices, vec![0, 1, 2]);
        let color0 = meshlet.vertices[0].values[color_index];
        let meshlet_id = ((f32_of(color0[0]) - 0.5) / 0.125 / 3.0).round() as u32;
        meshlet_ids.push(meshlet_id);
    }
    meshlet_ids.sort_unstable();
    assert_eq!(
        meshlet_ids,
        vec![0, 0, 1],
        "group ids restart per segment: first segment ids 0..1, zero segment skipped, third segment id 0"
    );
}

#[test]
fn mesh_indirect_zero_hardware() {
    run_probe("indirect_zero", verify_indirect_zero);
}

fn meshlets_for_frame(capture_path: &Path, frame: u32) -> u64 {
    let capture =
        lampas_direct3d::file::Capture::load(capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("capture load: {error}"));
    let event = execute_indirect_event(&capture, frame);
    let extraction = lampas_direct3d::windows::mesh_shader_capture(&capture, frame, event, true)
        .unwrap_or_else(|error| panic!("frame {frame} mesh extraction failed: {error}"));
    let layout = &extraction.plan.mesh_instrumented.layout;
    let geometry =
        lampas_frame::dxmesh::decode_mesh_mirror(layout, &extraction.bytes, extraction.meshlets)
            .expect("mesh bytes decode");
    assert_eq!(
        geometry.meshlets.len() as u64,
        extraction.meshlets,
        "every extracted meshlet decodes in frame {frame}"
    );
    for meshlet in &geometry.meshlets {
        assert_eq!(meshlet.vertex_count, 3, "meshlet emits three vertices");
        assert_eq!(meshlet.primitive_count, 1, "meshlet emits one triangle");
    }
    extraction.meshlets
}

fn verify_indirect_frames(_registry: &Path, capture_path: &Path, _directory: &Path) {
    let capture =
        lampas_direct3d::file::Capture::load(capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("capture load: {error}"));
    let frames = capture.frame_indices();
    assert!(frames.len() >= 2, "the capture holds two frames");
    let mut totals = [
        meshlets_for_frame(capture_path, frames[0]),
        meshlets_for_frame(capture_path, frames[1]),
    ];
    totals.sort_unstable();
    assert_eq!(
        totals,
        [1, 2],
        "back buffer parity selects distinct argument blocks: one capture frame dispatches one meshlet, the other two"
    );
}

#[test]
fn mesh_indirect_frames_hardware() {
    run_probe("indirect_frames", verify_indirect_frames);
}

fn verify_foreign_bypass(capture_path: &Path) {
    let capture =
        lampas_direct3d::file::Capture::load(capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("capture load: {error}"));
    let frame = first_frame(&capture);
    let entry = capture.frames.get(&frame).expect("frame one exists");
    assert!(
        !entry.submissions.is_empty(),
        "default capture of a swapchain application holds submissions"
    );
    for warning in &capture.warnings {
        assert!(
            warning.contains("foreign object is passed through unrecorded")
                || !warning.contains("untracked"),
            "no untracked abort-class warning survives; warnings: {:?}",
            capture.warnings
        );
    }
    if capture
        .warnings
        .iter()
        .any(|warning| warning.contains("foreign object is passed through unrecorded"))
    {
        eprintln!(
            "foreign passthrough exercised: {} warnings",
            capture.warnings.len()
        );
    }
}

#[test]
fn foreign_bypass_default_hardware() {
    let directory = TempDir::new("foreign");
    if compile_shader(
        directory.path(),
        "tests/fixtures/d3d_mesh_probe.ms.hlsl",
        "ms_6_5",
        "mesh.cso",
        &[],
    )
    .is_err()
    {
        eprintln!("skipping foreign bypass hardware test: dxc is not installed");
        return;
    }
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let name = "d3d-probe-foreign";
    let target = match launch_probe_with_apis(&registry, name, directory.path(), "direct", None) {
        Ok(target) => target,
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping foreign bypass hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("launch failed: {reason}"),
    };
    wait_alive(&registry, name);
    let capture = directory.path().join("foreign.lcap");
    match capture_frame(&registry, name, &capture) {
        Ok(()) => {}
        Err(reason) if skip_reason(&reason) => {
            eprintln!("skipping foreign bypass hardware test: {reason}");
            drop(target);
            return;
        }
        Err(reason) => {
            drop(target);
            panic!("capture failed: {reason}");
        }
    }
    assert!(capture.is_file(), "capture file exists");
    verify_foreign_bypass(&capture);
    drop(target);
}
