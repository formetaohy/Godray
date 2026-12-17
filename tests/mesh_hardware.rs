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
            "lampas-mesh-hardware-{name}-{}-{sequence}",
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

fn glslang() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("glslangValidator")];
    if let Some(sdk) = std::env::var_os("VULKAN_SDK") {
        candidates.push(PathBuf::from(sdk).join("Bin").join("glslangValidator.exe"));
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

fn compile_shader(directory: &Path) -> Result<PathBuf, String> {
    let Some(glslang) = glslang() else {
        return Err("glslangValidator is not installed".to_owned());
    };
    let output = directory.join("mesh.spv");
    let status = Command::new(glslang)
        .arg("-S")
        .arg("mesh")
        .arg("tests/fixtures/mesh_probe.mesh.glsl")
        .arg("-o")
        .arg(&output)
        .arg("--target-env")
        .arg("vulkan1.2")
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "glslangValidator failed: {}",
        text(&status.stderr)
    );
    Ok(output)
}

fn compile_tess_shaders(directory: &Path) -> Result<(), String> {
    let Some(glslang) = glslang() else {
        return Err("glslangValidator is not installed".to_owned());
    };
    for (stage, suffix) in [("vert", "vert"), ("tesc", "tesc"), ("tese", "tese")] {
        let output = directory.join(format!("{suffix}.spv"));
        let status = Command::new(&glslang)
            .arg("-S")
            .arg(stage)
            .arg(format!("tests/fixtures/tess_probe.{suffix}.glsl"))
            .arg("-o")
            .arg(&output)
            .arg("--target-env")
            .arg("vulkan1.2")
            .output()
            .unwrap();
        if !status.status.success() {
            return Err(format!(
                "tessellation {stage} compile failed: {}",
                text(&status.stderr)
            ));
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

fn launch_probe(registry: &Path, name: &str, shader: &Path, mode: &str) -> Result<Target, String> {
    let probe = env!("CARGO_BIN_EXE_lampas_mesh_probe");
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "vulkan", "--", probe])
        .env("LAMPAS_TARGET_DIR", registry)
        .env("LAMPAS_PROBE_SHADER", shader)
        .env("LAMPAS_PROBE_MODE", mode)
        .output()
        .unwrap();
    if !output.status.success() {
        return Err(format!("launch failed: {}", text(&output.stderr)));
    }
    Ok(Target {
        registry: registry.to_path_buf(),
        name: name.to_owned(),
    })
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

fn skip_reason(error: String) -> bool {
    error.contains("glslangValidator")
        || error.contains("mesh_shader")
        || error.contains("vulkan loader")
        || error.contains("present queue")
        || error.contains("vkCreateInstance")
}

fn mesh_events(
    capture: &lampas_frame::Capture,
    frame: u32,
) -> Vec<(u32, u32, lampas_frame::DrawCall)> {
    let model = lampas_frame::Frame::build(capture, frame).unwrap();
    model
        .events
        .iter()
        .filter_map(|event| {
            event
                .draw
                .clone()
                .map(|draw| (event.id.raw(), event.depth, draw))
        })
        .collect()
}

fn verify_positions(capture_path: &Path) {
    let mut capture = lampas_frame::Capture::load_verified(capture_path).unwrap();
    let events = mesh_events(&capture, 1);
    let direct: Vec<&(u32, u32, lampas_frame::DrawCall)> = events
        .iter()
        .filter(|(_, _, draw)| matches!(draw, lampas_frame::DrawCall::MeshTasks { .. }))
        .collect();
    assert!(
        !direct.is_empty(),
        "the capture holds no direct mesh task draw; events: {:?}",
        events
            .iter()
            .map(|(id, _, draw)| (*id, format!("{draw:?}")))
            .collect::<Vec<_>>()
    );
    let (event, depth, draw) = direct[0];
    let lampas_frame::DrawCall::MeshTasks { group_count } = draw else {
        unreachable!();
    };
    assert_eq!(
        *group_count,
        [2, 1, 1],
        "probe dispatches two meshlet groups"
    );
    let extraction = lampas_replay::mesh::extract(&capture, *event, *depth, 1, false, 2, None)
        .unwrap_or_else(|error| panic!("mesh extraction failed: {error}"));
    capture
        .attach_content(capture_path, |frame_id, _, _| frame_id == 1)
        .ok();
    let output = extraction
        .mesh_output
        .as_ref()
        .expect("mesh output layout is present");
    assert_eq!(extraction.meshlets, 2, "two meshlets were dispatched");
    assert_eq!(output.max_vertices, 3, "max_vertices=3");
    assert_eq!(output.max_primitives, 1, "max_primitives=1");
    let geometry = lampas_frame::meshgeom::decode_mesh(output, &extraction.bytes, 2)
        .expect("mesh bytes decode");
    assert_eq!(geometry.meshlets.len(), 2);
    for meshlet in &geometry.meshlets {
        assert_eq!(meshlet.vertex_count, 3, "meshlet emits three vertices");
        assert_eq!(meshlet.primitive_count, 1, "meshlet emits one triangle");
        assert_eq!(meshlet.primitives[0].indices, vec![0, 1, 2]);
    }
    let position_index = geometry
        .vertex_columns
        .iter()
        .position(|column| column.built_in.as_deref() == Some("Position"))
        .expect("position column");
    let color_index = geometry
        .vertex_columns
        .iter()
        .position(|column| column.location == Some(0))
        .expect("outColor column");
    let f32_of = |value: f64| -> f32 { value as f32 };
    for meshlet in &geometry.meshlets {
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
                    f32_of(position[component]),
                    expected[component],
                    "position mismatch meshlet {} vertex {} component {}",
                    meshlet.meshlet,
                    vertex.vertex,
                    component
                );
            }
            let color = vertex.values[color_index];
            let index = (meshlet.meshlet as f32) * 3.0 + vertex_id;
            let expected_color = [
                index * 0.125 + 0.5,
                vertex_id * 0.3 + 0.1,
                meshlet_id * 0.7 + 0.05,
                1.0,
            ];
            for component in 0..4 {
                assert_eq!(
                    f32_of(color[component]),
                    expected_color[component],
                    "color mismatch meshlet {} vertex {} component {}",
                    meshlet.meshlet,
                    vertex.vertex,
                    component
                );
            }
        }
    }
    let export =
        lampas_frame::meshgeom::decode_export_mesh(&geometry).expect("mesh exports a position");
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
}

fn verify_indirect(capture_path: &Path) {
    let mut capture = lampas_frame::Capture::load_verified(capture_path).unwrap();
    capture
        .attach_content(capture_path, |frame_id, _, _| frame_id == 1)
        .ok();
    let events = mesh_events(&capture, 1);
    let indirect: Vec<&(u32, u32, lampas_frame::DrawCall)> = events
        .iter()
        .filter(|(_, _, draw)| matches!(draw, lampas_frame::DrawCall::MeshTasksIndirect { .. }))
        .collect();
    assert!(
        !indirect.is_empty(),
        "the capture holds no indirect mesh task draw"
    );
    let (event, depth, _) = indirect[0];
    for sub in 0..2u32 {
        let patch = indirect_patch(&capture, *event, sub, 12);
        let extraction =
            lampas_replay::mesh::extract(&capture, *event, *depth, 1, false, 2, patch.as_ref())
                .unwrap_or_else(|error| panic!("indirect sub {sub} extraction failed: {error}"));
        let output = extraction
            .mesh_output
            .as_ref()
            .expect("mesh output layout is present");
        let geometry =
            lampas_frame::meshgeom::decode_mesh(output, &extraction.bytes, extraction.meshlets)
                .expect("mesh bytes decode");
        let emitted: u32 = geometry
            .meshlets
            .iter()
            .map(|meshlet| meshlet.vertex_count)
            .sum();
        assert!(
            emitted == 6 || emitted == 3,
            "sub {sub} emitted {emitted} vertices across {} meshlets",
            geometry.meshlets.len()
        );
        for meshlet in &geometry.meshlets {
            assert_eq!(meshlet.primitives.len(), meshlet.primitive_count as usize);
            for primitive in &meshlet.primitives {
                assert_eq!(primitive.indices.len(), 3, "triangle indices");
            }
        }
    }
}

fn indirect_patch(
    capture: &lampas_frame::Capture,
    event: u32,
    sub: u32,
    stride: u32,
) -> Option<lampas_replay::mesh::MeshPatch> {
    let model = lampas_frame::Frame::build(capture, 1).unwrap();
    let entry = model.events.iter().find(|entry| entry.id.raw() == event)?;
    let draw = entry.draw.as_ref()?;
    let lampas_frame::DrawCall::MeshTasksIndirect { buffer, offset, .. } = draw else {
        return None;
    };
    let base = *offset + u64::from(sub) * u64::from(stride);
    let writes = [base, base + 4, base + 8]
        .iter()
        .map(|address| lampas_replay::mesh::MeshPatchWrite {
            buffer: *buffer,
            offset: *address,
            bytes: 1u32.to_le_bytes().to_vec(),
        })
        .collect();
    Some(lampas_replay::mesh::MeshPatch { writes })
}

fn run_probe(mode: &str, verify: fn(&Path)) {
    let directory = TempDir::new(mode);
    let shader = if mode.starts_with("tess") {
        match compile_tess_shaders(directory.path()) {
            Ok(()) => directory.path().join("mesh.spv"),
            Err(reason) => {
                eprintln!("skipping mesh {mode} hardware test: {reason}");
                return;
            }
        }
    } else {
        match compile_shader(directory.path()) {
            Ok(shader) => shader,
            Err(reason) => {
                eprintln!("skipping mesh {mode} hardware test: {reason}");
                return;
            }
        }
    };
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let name = format!("probe-{mode}");
    let target = match launch_probe(&registry, &name, &shader, mode) {
        Ok(target) => target,
        Err(reason) if skip_reason(reason.clone()) => {
            eprintln!("skipping mesh {mode} hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("launch failed: {reason}"),
    };
    wait_alive(&registry, &name);
    let capture = directory.path().join(format!("{mode}.lcap"));
    match capture_frame(&registry, &name, &capture) {
        Ok(()) => {}
        Err(reason) if skip_reason(reason.clone()) => {
            eprintln!("skipping mesh {mode} hardware test: {reason}");
            drop(target);
            return;
        }
        Err(reason) => {
            drop(target);
            panic!("capture failed: {reason}");
        }
    }
    assert!(capture.is_file(), "capture file exists");
    verify(&capture);
    drop(target);
}

#[test]
fn mesh_direct_hardware() {
    run_probe("direct", verify_positions);
}

#[test]
fn mesh_indirect_hardware() {
    run_probe("indirect", verify_indirect);
}

fn tess_draw_event(capture: &lampas_frame::Capture, frame: u32) -> (u32, u32) {
    let events = mesh_events(capture, frame);
    let entry = events
        .iter()
        .find(|(_, _, draw)| matches!(draw, lampas_frame::DrawCall::Vertices { .. }))
        .unwrap_or_else(|| {
            panic!(
                "the capture holds no tessellation vertex draw; events: {:?}",
                events
                    .iter()
                    .map(|(id, _, draw)| (*id, format!("{draw:?}")))
                    .collect::<Vec<_>>()
            )
        });
    (entry.0, entry.1)
}

fn verify_tessellation(capture_path: &Path) {
    let mut capture = lampas_frame::Capture::load_verified(capture_path).unwrap();
    capture
        .attach_content(capture_path, |frame_id, _, _| frame_id == 1)
        .ok();
    let (event, depth) = tess_draw_event(&capture, 1);
    let extraction = lampas_replay::posttes::extract_tessellation(&capture, event, depth, 1, false)
        .unwrap_or_else(|error| panic!("tessellation extraction failed: {error}"));
    assert_eq!(
        extraction.control_points, 4,
        "four control points per patch"
    );
    assert_eq!(
        extraction.patches, 12,
        "four patches across three instances"
    );
    assert_eq!(extraction.instances, 3, "probe draws three instances");
    let input = lampas_frame::tessgeom::TessDecodeInput {
        output: &extraction.output,
        control: &extraction.control,
        control_bytes: &extraction.control_bytes,
        bytes: &extraction.bytes,
        vertex_base: extraction.vertex_base,
        patches: extraction.patches,
        instance: 0,
        instances: extraction.instances,
        mode: extraction.mode,
    };
    let geometry =
        lampas_frame::tessgeom::decode_tessellation(&input).expect("tessellation bytes decode");
    for patch in 0..12u32 {
        let levels = lampas_frame::tessgeom::read_control_levels(
            &extraction.control,
            &extraction.control_bytes,
            patch,
        )
        .unwrap_or_else(|| panic!("patch {patch} control levels decode"));
        assert_eq!(
            levels.outer,
            [2.0, 2.5, 3.0, 3.5],
            "patch {patch} outer levels are the deterministic probe constants"
        );
        assert_eq!(
            levels.inner,
            [3.0, 5.0],
            "patch {patch} inner levels are the deterministic probe constants"
        );
    }
    let stride = extraction.control.stride as usize;
    let position_index = geometry
        .columns
        .iter()
        .position(|column| column.built_in.as_deref() == Some("Position"))
        .expect("position column");
    let color_index = geometry
        .columns
        .iter()
        .position(|column| column.name.contains("fragment_color"))
        .expect("fragment_color column");
    let control_positions = |patch: u32| -> [[f32; 3]; 4] {
        let mut result = [[0.0f32; 3]; 4];
        for (point, slot) in result.iter_mut().enumerate() {
            let base = (patch as usize * 4 + point) * stride;
            let end = base + 12;
            assert!(
                end <= extraction.control_bytes.len(),
                "control point record in bounds patch {patch} point {point}"
            );
            for component in 0..3 {
                slot[component] = f32::from_le_bytes(
                    extraction.control_bytes[base + component * 4..base + component * 4 + 4]
                        .try_into()
                        .expect("four bytes"),
                );
            }
        }
        result
    };
    let record_count = geometry.vertices.len();
    assert!(record_count > 0, "tessellation emits vertex records");
    let mut key_sets: Vec<std::collections::BTreeSet<(u32, u32, u32)>> =
        vec![std::collections::BTreeSet::new(); 12];
    for row in 0..record_count {
        let key = geometry.vertex_key[row];
        let patch = geometry.vertex_patch[row];
        let (u, v, z) = key.float();
        assert!(
            (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) && z == 0.0,
            "tesscoord in range for quad vertex {row} patch {patch}: ({u}, {v}, {z})"
        );
        key_sets[patch as usize].insert((key.x, key.y, key.z));
        let color = &geometry.vertices[row][color_index];
        assert_eq!(
            color[0] as f32, u,
            "color red passes tesscoord u bit-exactly vertex {row} patch {patch}"
        );
        assert_eq!(
            color[1] as f32, v,
            "color green passes tesscoord v bit-exactly vertex {row} patch {patch}"
        );
        assert_eq!(
            color[2] as f32, z,
            "color blue passes tesscoord z bit-exactly vertex {row} patch {patch}"
        );
        let points = control_positions(patch);
        let mut expected = [0.0f64; 3];
        for component in 0..3 {
            let a = points[0][component] as f64;
            let b = points[1][component] as f64;
            let c = points[2][component] as f64;
            let d = points[3][component] as f64;
            expected[component] = a * (1.0 - u as f64) * (1.0 - v as f64)
                + b * u as f64 * (1.0 - v as f64)
                + c * u as f64 * v as f64
                + d * (1.0 - u as f64) * v as f64;
        }
        let position = &geometry.vertices[row][position_index];
        for component in 0..3 {
            assert!(
                (position[component] as f64 - expected[component]).abs() <= 2.0e-4,
                "bilinear position vertex {row} patch {patch} component {component}: {} vs {}",
                position[component],
                expected[component]
            );
        }
    }
    for (patch, keys) in key_sets.iter().enumerate() {
        assert!(!keys.is_empty(), "patch {patch} holds captured vertices");
    }
    for (patch, keys) in key_sets.iter().enumerate().skip(1) {
        assert_eq!(
            *keys, key_sets[0],
            "patch {patch} key set repeats patch 0: identical levels yield identical vertices"
        );
    }
    let reference = &key_sets[0];
    let edge_count = |component: fn(&(u32, u32, u32)) -> u32, bits: u32| -> usize {
        reference
            .iter()
            .filter(|key| component(key) == bits)
            .count()
    };
    assert!(
        edge_count(|key| key.0, 0.0f32.to_bits()) >= 3
            && edge_count(|key| key.0, 1.0f32.to_bits()) >= 3
            && edge_count(|key| key.1, 0.0f32.to_bits()) >= 3
            && edge_count(|key| key.1, 1.0f32.to_bits()) >= 3,
        "all four outer edges subdivide into multiple vertices"
    );
    assert!(
        geometry.primitives.len() >= record_count / 2,
        "tessellation exports dense primitive topology: {} primitives {} vertices",
        geometry.primitives.len(),
        record_count
    );
    for primitive in &geometry.primitives {
        for index in &primitive.vertex {
            assert!(
                (*index as usize) < record_count,
                "primitive index {index} in range"
            );
        }
    }
    let export = lampas_frame::tessgeom::export_mesh(&geometry, &extraction.output)
        .expect("tessellation obj export decode");
    assert_eq!(
        export.position.len(),
        record_count,
        "obj export covers every captured vertex"
    );
    assert!(
        !export.primitive.is_empty(),
        "obj export carries tessellation primitives"
    );
    let cage = lampas_replay::cage::extract_cage(&capture, event, depth, 1, false)
        .unwrap_or_else(|error| panic!("cage extraction failed: {error}"));
    assert_eq!(cage.patches, 12, "cage covers the same twelve patches");
    assert_eq!(cage.instances, 3, "cage extraction reports three instances");
    let cage_stride = cage.output.stride as usize;
    let mut exact_points = 0u32;
    for patch in 0..cage.patches {
        let probe = control_positions(patch);
        for (point, expected) in probe.iter().enumerate() {
            let base = (patch as usize * 4 + point) * cage_stride;
            if base + 12 > cage.bytes.len() {
                continue;
            }
            let matches = (0..3).all(|component| {
                let captured = f32::from_le_bytes(
                    cage.bytes[base + component * 4..base + component * 4 + 4]
                        .try_into()
                        .expect("four bytes"),
                );
                captured == expected[component]
            });
            if matches {
                exact_points += 1;
            }
        }
    }
    assert_eq!(
        exact_points, 48,
        "cage control output matches control extraction byte-for-byte across all patches"
    );
}

#[test]
fn tess_hardware() {
    run_probe("tess", verify_tessellation);
}
