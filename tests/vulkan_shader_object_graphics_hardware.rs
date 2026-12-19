#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use lampas_frame::{DrawCall, EventKind};
use lampas_model::vulkan::Object;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-shader-object-graphics-hardware-{name}-{}",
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

fn compile_stage(
    glslang: &Path,
    directory: &Path,
    stage: &str,
    fixture: &str,
    output: &str,
) -> Result<(), String> {
    let status = Command::new(glslang)
        .arg("-S")
        .arg(stage)
        .arg(format!("tests/fixtures/{fixture}"))
        .arg("-o")
        .arg(directory.join(output))
        .arg("--target-env")
        .arg("vulkan1.2")
        .output()
        .unwrap();
    if !status.status.success() {
        return Err(format!(
            "glslangValidator failed for {fixture}: {}",
            text(&status.stderr)
        ));
    }
    Ok(())
}

fn compile_shaders(directory: &Path) -> Result<(), String> {
    let Some(glslang) = glslang() else {
        return Err("glslangValidator is not installed".to_owned());
    };
    for (stage, fixture, output) in [
        ("vert", "shader_object.vert.glsl", "vert.spv"),
        ("frag", "shader_object.frag.glsl", "frag.spv"),
        ("frag", "shader_object_solid.frag.glsl", "solid.spv"),
        ("vert", "shader_object_geom.vert.glsl", "geom_vert.spv"),
        ("geom", "shader_object.geom.glsl", "geom.spv"),
        ("vert", "tess_probe.vert.glsl", "tess_vert.spv"),
        ("tesc", "tess_probe.tesc.glsl", "tess_tesc.spv"),
        ("tese", "tess_probe.tese.glsl", "tess_tese.spv"),
        ("mesh", "mesh_probe.mesh.glsl", "mesh.spv"),
    ] {
        compile_stage(&glslang, directory, stage, fixture, output)?;
    }
    Ok(())
}

fn output_log(registry: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(registry.join(name).join("output.log")).ok()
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

fn launch(registry: &Path, name: &str, shaders: &Path) -> Result<Target, String> {
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_shader_object_graphics_probe"));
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
            let log = output_log(registry, name).unwrap_or_default();
            panic!("target {name} never appeared in the registry:\n{log}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("glslangValidator")
        || reason.contains("shader object unsupported")
        || reason.contains("shader object graphics unsupported")
        || reason.contains("vulkan loader")
        || reason.contains("vkCreateInstance")
        || reason.contains("vkCreateDevice")
        || reason.contains("not running")
        || reason.contains("LAMPAS_PROBE_SHADER_DIR")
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

fn count_lines(text: &str, prefix: &str) -> usize {
    text.lines().filter(|line| line.starts_with(prefix)).count()
}

#[test]
fn shader_object_graphics_geometry_and_linked_debug_hardware() {
    let directory = TempDir::new("graphics");
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&shaders).unwrap();
    if let Err(reason) = compile_shaders(&shaders) {
        if skip(&reason) {
            eprintln!("skipping Vulkan shader object graphics hardware test: {reason}");
            return;
        }
        panic!("{reason}");
    }
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match launch(&registry, "shader-object-graphics", &shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan shader object graphics hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("shader object graphics probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("shader-object-graphics.lcap");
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
            eprintln!("skipping Vulkan shader object graphics hardware test: {reason}");
            return;
        }
        panic!("shader object graphics capture failed: {reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");

    let capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let model = lampas_frame::Frame::build(&capture, frame).unwrap();
    let mut main = None;
    let mut tess = None;
    let mut geometry = None;
    let mut mesh = None;
    for event in &model.events {
        if event.kind != EventKind::Draw || event.pipeline.is_some() {
            continue;
        }
        let Some(state) = event.state.as_ref() else {
            continue;
        };
        let flags = |flag: u32| state.shader_objects.keys().any(|stage| stage & flag != 0);
        if matches!(event.draw, Some(DrawCall::MeshTasks { .. })) && flags(0x80) {
            mesh = Some(event.id.raw());
        } else if flags(0x2) || flags(0x4) {
            tess = Some(event.id.raw());
        } else if flags(0x8) {
            geometry = Some(event.id.raw());
        } else if flags(0x1) && flags(0x10) {
            main = Some(event.id.raw());
        }
    }
    let main = main.expect("capture holds the linked vertex fragment draw");
    let tess = tess.expect("capture holds the tessellation shader object draw");
    let geometry = geometry.expect("capture holds the geometry shader object draw");
    let mesh = mesh.expect("capture holds the mesh shader object draw");
    let event = model
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == main)
        .unwrap();
    let state = event.state.as_ref().unwrap();
    let object_of = |stage: u32| {
        *state
            .shader_objects
            .iter()
            .find_map(|(flags, id)| (*flags == stage).then_some(id))
            .expect("stage shader object")
    };
    let vertex_object = object_of(0x1);
    let fragment_object = object_of(0x10);
    let Object::ShaderObject(vertex) = &capture
        .objects
        .get(vertex_object)
        .map(|entry| &entry.object)
        .unwrap()
    else {
        panic!("vertex object is not a shader object");
    };
    let Object::ShaderObject(fragment) = &capture
        .objects
        .get(fragment_object)
        .map(|entry| &entry.object)
        .unwrap()
    else {
        panic!("fragment object is not a shader object");
    };
    assert!(vertex.link_group != 0 && vertex.link_group == fragment.link_group);
    assert!(vertex.linked() && fragment.linked());

    let frame_arg = frame.to_string();
    let main_arg = main.to_string();
    let replay = run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "shader object graphics replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "shader object graphics replay is not clean:\n{replay}"
    );
    let trace_vertex = run_ok(
        &registry,
        &[
            "trace",
            &capture_arg,
            &main_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "vertex",
            "--vertex",
            "0",
            "--validate",
        ],
        "shader object vertex trace",
    );
    assert!(
        trace_vertex.contains(&format!(
            "trace shaderObject {} stage vertex",
            vertex_object.raw()
        )) && trace_vertex.contains("=> 10")
            && trace_vertex.contains("=> 30")
            && trace_vertex.contains("validate active messages=0"),
        "vertex trace on the linked shader object group failed:\n{trace_vertex}"
    );
    let trace_fragment = run_ok(
        &registry,
        &[
            "trace",
            &capture_arg,
            &main_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "fragment",
            "--pixel",
            "8",
            "8",
            "--validate",
        ],
        "shader object fragment trace",
    );
    assert!(
        trace_fragment.contains(&format!(
            "trace shaderObject {} stage fragment",
            fragment_object.raw()
        )) && trace_fragment.contains("=> 15")
            && trace_fragment.contains("=> 30")
            && trace_fragment.contains("validate active messages=0"),
        "fragment trace on the linked shader object group failed:\n{trace_fragment}"
    );
    for (stage, object) in [("vertex", vertex_object), ("fragment", fragment_object)] {
        let instrumentation = run_ok(
            &registry,
            &[
                "instrumentation",
                &capture_arg,
                "--frame",
                &frame_arg,
                "--event",
                &main_arg,
                "--stage",
                stage,
                "--validate",
            ],
            "shader object instrumentation",
        );
        assert!(
            instrumentation.contains(&format!(
                "instrumentation frame {frame} event {main} stage {stage} shaderObject {}",
                object.raw()
            )) && instrumentation.contains("validate active messages=0"),
            "linked shader object {stage} instrumentation failed:\n{instrumentation}"
        );
    }
    let messages = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &main_arg,
            "--frame",
            &frame_arg,
            "--limit",
            "64",
            "--validate",
        ],
        "shader object messages",
    );
    assert!(
        messages.contains(&format!(
            "messages event={main} shaderObject={}",
            vertex_object.raw()
        )) && messages.contains("stage=vertex")
            && messages.contains("text=\"vertex value=10 tripled=30\"")
            && messages.contains("stage=fragment")
            && messages.contains("text=\"fragment value=15 doubled=30\"")
            && messages.contains("validate active messages=0"),
        "multi-stage shader object messages failed:\n{messages}"
    );

    let reflection = run_ok(
        &registry,
        &["reflection", &capture_arg],
        "shader object reflection",
    );
    assert!(
        reflection.contains(&format!(
            "shader shaderObject:{} stage=fragment",
            fragment_object.raw()
        )) && reflection.contains(&format!(
            "pushConstant shaderObject:{}",
            fragment_object.raw()
        )) && reflection.contains("path=tint")
            && reflection.contains("type=floatx4"),
        "shader object push constant reflection failed:\n{reflection}"
    );
    let constants_text = run_ok(
        &registry,
        &["constants", &capture_arg, &main_arg, "--frame", &frame_arg],
        "shader object constants",
    );
    assert!(
        constants_text.contains("kind=pushConstant")
            && constants_text.contains("path=tint")
            && constants_text.contains("value=(0.5,0.25,0.75,1.0)"),
        "shader object push constant values failed:\n{constants_text}"
    );
    let history_text = run_ok(
        &registry,
        &["history", &capture_arg, "8", "8", "--frame", &frame_arg],
        "shader object history",
    );
    assert!(
        history_text.contains(&format!("event {main} draw"))
            && history_text.contains("outcome=wrote"),
        "shader object pixel history failed:\n{history_text}"
    );
    let geometry_text = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &main_arg,
            "--frame",
            &frame_arg,
            "--validate",
        ],
        "shader object geometry decode",
    );
    assert!(
        geometry_text.contains("column location=0 binding=0 format=VK_FORMAT_R32G32B32A32_SFLOAT")
            && geometry_text.contains("-1,-1,0,1")
            && geometry_text.contains("3,-1,0,1")
            && geometry_text.contains("stage vertex inputs=")
            && geometry_text.contains("stageColumn vertex output name=gl_Position format=float4 builtin=Position components=4")
            && geometry_text.contains("stageColumn vertex input name=inPosition location=0 format=float4 components=4")
            && geometry_text.contains("validate active messages=0"),
        "shader object geometry decode failed:\n{geometry_text}"
    );
    let geometry_json = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &main_arg,
            "--frame",
            &frame_arg,
            "--validate",
            "--json",
        ],
        "shader object geometry json",
    );
    let parsed: serde_json::Value = serde_json::from_str(&geometry_json).unwrap();
    assert_eq!(parsed["event"], main);
    assert_eq!(
        parsed["draw"]["columns"][0]["format"],
        "VK_FORMAT_R32G32B32A32_SFLOAT"
    );
    assert_eq!(parsed["draw"]["rows"].as_array().unwrap().len(), 3);
    assert_eq!(parsed["draw"]["rows"][0]["values"][0][0], -1.0);
    assert!(
        parsed["stages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|stage| stage["stage"] == "vertex"
                && stage["outputs"].as_array().unwrap().iter().any(|column| {
                    column["name"] == "gl_Position"
                        && column["builtin"] == "Position"
                        && column["format"] == "float4"
                })),
        "geometry stages missing vertex output columns: {geometry_json}"
    );
    assert_eq!(parsed["validation"]["errors"], 0);
    let main_obj = directory.path().join("main.obj");
    let main_export = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &main_arg,
            "--frame",
            &frame_arg,
            "--out",
            &main_obj.to_string_lossy(),
            "--force",
            "--validate",
        ],
        "shader object vertex export",
    );
    let main_obj_text = std::fs::read_to_string(&main_obj).unwrap();
    assert!(
        main_export.contains("vertices=3 primitives=1")
            && main_export.contains("validate active messages=0")
            && main_obj_text.contains("v -1 -1 0")
            && main_obj_text.contains("f 1 2 3"),
        "linked shader object vertex export failed:\n{main_export}\n{main_obj_text}"
    );
    let main_export_json = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &main_arg,
            "--frame",
            &frame_arg,
            "--out",
            &main_obj.to_string_lossy(),
            "--force",
            "--validate",
            "--json",
        ],
        "shader object vertex export json",
    );
    let parsed: serde_json::Value = serde_json::from_str(&main_export_json).unwrap();
    assert_eq!(parsed["export"]["vertices"], 3);
    assert_eq!(parsed["export"]["primitives"], 1);
    assert_eq!(parsed["export"]["stage"], "vertex");
    assert_eq!(parsed["export"]["instance"], 0);
    assert_eq!(parsed["validation"]["errors"], 0);

    let tess_arg = tess.to_string();
    let tess_obj = directory.path().join("tess.obj");
    let tess_export = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &tess_arg,
            "--frame",
            &frame_arg,
            "--out",
            &tess_obj.to_string_lossy(),
            "--force",
            "--validate",
        ],
        "shader object tessellation export",
    );
    let tess_text = std::fs::read_to_string(&tess_obj).unwrap();
    assert!(
        tess_export.contains("patches=1")
            && tess_export.contains("matched=")
            && tess_export.contains("validate active messages=0")
            && count_lines(&tess_text, "v ") > 0
            && count_lines(&tess_text, "f ") > 0,
        "shader object tessellation export failed:\n{tess_export}\n{tess_text}"
    );
    let cage_obj = directory.path().join("cage.obj");
    let cage_export = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &tess_arg,
            "--frame",
            &frame_arg,
            "--cage",
            "--out",
            &cage_obj.to_string_lossy(),
            "--force",
            "--validate",
        ],
        "shader object control cage export",
    );
    let cage_text = std::fs::read_to_string(&cage_obj).unwrap();
    assert!(
        cage_export.contains("patches=1 controlPoints=4")
            && cage_export.contains("validate active messages=0")
            && cage_export.contains("stage tessellation-control inputs=")
            && cage_export.contains("stageColumn tessellation-control output name=evaluation_position location=0 format=float3 components=3 array=4")
            && count_lines(&cage_text, "v ") == 4
            && count_lines(&cage_text, "l ") == 4,
        "shader object control cage export failed:\n{cage_export}\n{cage_text}"
    );
    let stage_obj = directory.path().join("stage.obj");
    let tess_stage_export = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &tess_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "tessellation-control",
            "--out",
            &stage_obj.to_string_lossy(),
            "--force",
            "--validate",
            "--json",
        ],
        "shader object tessellation control stage export",
    );
    let parsed: serde_json::Value = serde_json::from_str(&tess_stage_export).unwrap();
    assert_eq!(parsed["export"]["stage"], "tessellation-control");
    assert_eq!(parsed["export"]["patches"], 1);
    assert_eq!(parsed["export"]["control_points"], 4);
    assert!(
        parsed["stages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|stage| stage["stage"] == "tessellation-control"),
        "{tess_stage_export}"
    );
    let tess_stage_export = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &tess_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "tessellation-evaluation",
            "--out",
            &stage_obj.to_string_lossy(),
            "--force",
            "--validate",
            "--json",
        ],
        "shader object tessellation evaluation stage export",
    );
    let parsed: serde_json::Value = serde_json::from_str(&tess_stage_export).unwrap();
    assert_eq!(parsed["export"]["stage"], "tessellation-evaluation");
    assert_eq!(parsed["export"]["patches"], 1);
    let tess_stage_export = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &tess_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "vertex",
            "--out",
            &stage_obj.to_string_lossy(),
            "--force",
            "--validate",
            "--json",
        ],
        "shader object tessellation vertex stage export",
    );
    let parsed: serde_json::Value = serde_json::from_str(&tess_stage_export).unwrap();
    assert_eq!(parsed["export"]["stage"], "vertex");
    assert!(
        parsed["stages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|stage| stage["stage"] == "vertex"
                && stage["outputs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|column| { column["name"] == "gl_Position" })),
        "{tess_stage_export}"
    );

    let geometry_arg = geometry.to_string();
    let geometry_obj = directory.path().join("geometry.obj");
    let geometry_export = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &geometry_arg,
            "--frame",
            &frame_arg,
            "--out",
            &geometry_obj.to_string_lossy(),
            "--force",
            "--validate",
        ],
        "shader object geometry export",
    );
    let geometry_text = std::fs::read_to_string(&geometry_obj).unwrap();
    assert!(
        geometry_export.contains("vertices=3 primitives=1")
            && geometry_export.contains("validate active messages=0")
            && geometry_export.contains("stage geometry inputs=")
            && geometry_export.contains("stageColumn geometry input name=gl_in")
            && geometry_text.contains("v 0.25 0 0")
            && geometry_text.contains("v 1.25 0 0")
            && geometry_text.contains("v 0.25 1 0")
            && geometry_text.contains("f 1 2 3"),
        "shader object geometry export failed:\n{geometry_export}\n{geometry_text}"
    );
    let geometry_stage_export = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &geometry_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "vertex",
            "--out",
            &stage_obj.to_string_lossy(),
            "--force",
            "--validate",
            "--json",
        ],
        "shader object geometry vertex stage export",
    );
    let parsed: serde_json::Value = serde_json::from_str(&geometry_stage_export).unwrap();
    assert_eq!(parsed["export"]["stage"], "vertex");
    assert!(parsed["export"]["vertices"].as_u64().unwrap() > 0);
    let unsupported_stage = lampas(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &main_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "geometry",
            "--out",
            &stage_obj.to_string_lossy(),
            "--force",
        ],
    );
    assert!(!unsupported_stage.status.success());
    assert!(
        text(&unsupported_stage.stderr).contains("has no geometry shader stage"),
        "{}",
        text(&unsupported_stage.stderr)
    );

    let mesh_arg = mesh.to_string();
    let mesh_text = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &mesh_arg,
            "--frame",
            &frame_arg,
            "--validate",
        ],
        "shader object mesh geometry",
    );
    assert!(
        mesh_text.contains("meshlets=2")
            && mesh_text.contains("builtin=Position")
            && mesh_text.contains("primitive indices")
            && mesh_text.contains("stage mesh inputs=")
            && mesh_text.contains("stageColumn mesh output name=outColor location=0 format=float4 components=4 array=3")
            && mesh_text.contains("stageColumn mesh output name=gl_MeshVerticesEXT.gl_Position format=float4 builtin=Position components=4 array=3")
            && mesh_text.contains("validate active messages=0"),
        "shader object mesh geometry failed:\n{mesh_text}"
    );
    let mesh_obj = directory.path().join("mesh.obj");
    let mesh_export = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &mesh_arg,
            "--frame",
            &frame_arg,
            "--out",
            &mesh_obj.to_string_lossy(),
            "--force",
            "--validate",
        ],
        "shader object mesh export",
    );
    let mesh_text = std::fs::read_to_string(&mesh_obj).unwrap();
    assert!(
        mesh_export.contains("vertices=6 primitives=2 meshlets=2 sub=0")
            && mesh_export.contains("validate active messages=0")
            && count_lines(&mesh_text, "v ") == 6
            && count_lines(&mesh_text, "f ") == 2,
        "shader object mesh export failed:\n{mesh_export}\n{mesh_text}"
    );
    let mesh_stage_export = run_ok(
        &registry,
        &[
            "geometry",
            &capture_arg,
            &mesh_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "mesh",
            "--out",
            &stage_obj.to_string_lossy(),
            "--force",
            "--validate",
            "--json",
        ],
        "shader object mesh stage export",
    );
    let parsed: serde_json::Value = serde_json::from_str(&mesh_stage_export).unwrap();
    assert_eq!(parsed["export"]["stage"], "mesh");
    assert_eq!(parsed["export"]["meshlets"], 2);

    let replacement = directory.path().join("vertex.spv");
    std::fs::write(&replacement, &vertex.code).unwrap();
    let override_arg = format!("{}={}", vertex_object.raw(), replacement.display());
    let overridden = run_ok(
        &registry,
        &[
            "replay",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--shader",
            &override_arg,
            "--validate",
        ],
        "linked shader object override",
    );
    assert!(
        overridden.contains(&format!("override shader {}", vertex_object.raw()))
            && overridden.contains("validate active messages=0"),
        "linked shader object override failed:\n{overridden}"
    );
}
