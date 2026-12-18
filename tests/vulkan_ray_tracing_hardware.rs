#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use lampas_frame::EventKind;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-vulkan-ray-tracing-hardware-{name}-{}",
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

fn compile_shaders(directory: &Path) -> Result<(), String> {
    let Some(glslang) = glslang() else {
        return Err("glslangValidator is not installed".to_owned());
    };
    let shaders = [
        ("rgen", "ray_tracing_probe.rgen.glsl", "raygen.spv"),
        (
            "rgen",
            "ray_tracing_probe.linked.rgen.glsl",
            "linked_raygen.spv",
        ),
        ("rmiss", "ray_tracing_probe.miss_a.glsl", "miss_a.spv"),
        ("rmiss", "ray_tracing_probe.miss_b.glsl", "miss_b.spv"),
        ("rahit", "ray_tracing_probe.ahit.glsl", "ahit.spv"),
        ("rchit", "ray_tracing_probe.chit.glsl", "chit.spv"),
        ("rchit", "ray_tracing_probe.pchit.glsl", "pchit.spv"),
        ("rint", "ray_tracing_probe.isect.glsl", "isect.spv"),
        ("rcall", "ray_tracing_probe.call.glsl", "call.spv"),
    ];
    for (stage, fixture, output_name) in shaders {
        let output = directory.join(output_name);
        let status = Command::new(&glslang)
            .arg("-S")
            .arg(stage)
            .arg(format!("tests/fixtures/{fixture}"))
            .arg("-o")
            .arg(&output)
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
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_vk_ray_tracing_probe"));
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
        || reason.contains("ray tracing unsupported")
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

#[test]
fn ray_tracing_pipeline_trace_instrumentation_messages_hardware() {
    let directory = TempDir::new("debug");
    let shaders = directory.path().join("shaders");
    std::fs::create_dir_all(&shaders).unwrap();
    if let Err(reason) = compile_shaders(&shaders) {
        if skip(&reason) {
            eprintln!("skipping Vulkan ray tracing hardware test: {reason}");
            return;
        }
        panic!("{reason}");
    }
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let target = match launch(&registry, "ray-tracing", &shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Vulkan ray tracing hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("ray tracing probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("ray-tracing.lcap");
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
            eprintln!("skipping Vulkan ray tracing hardware test: {reason}");
            return;
        }
        panic!("ray tracing capture failed: {reason}");
    }
    drop(target);
    run_ok(&registry, &["validate", &capture_arg], "capture validation");

    let capture = lampas_frame::Capture::load_verified(&capture_path).unwrap();
    let frame = *capture.frames.first().expect("capture holds a frame");
    let model = lampas_frame::Frame::build(&capture, frame).unwrap();
    let trace_event = model
        .events
        .iter()
        .find(|event| event.kind == EventKind::Dispatch && event.pipeline.is_some())
        .expect("capture holds the ray tracing dispatch");
    let event_arg = trace_event.id.raw().to_string();
    let frame_arg = frame.to_string();

    let replay = run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        "ray tracing replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "ray tracing replay is not clean:\n{replay}"
    );
    let pipelines = run_ok(
        &registry,
        &["pipelines", &capture_arg],
        "ray tracing pipelines",
    );
    assert!(
        pipelines.contains("groups=6[")
            && pipelines.contains("3:triangles:ch=4,ah=3,is=-")
            && pipelines.contains("4:general:5")
            && pipelines.contains("5:triangles:ch=4,ah=-,is=-"),
        "ray tracing pipelines did not map shader groups:\n{pipelines}"
    );
    let draw = run_ok(
        &registry,
        &["draw", &capture_arg, &event_arg, "--frame", &frame_arg],
        "ray tracing draw",
    );
    assert!(
        draw.contains("rt stages=")
            && draw.contains("groups=6[")
            && draw.contains("3:triangles:ch=4,ah=3,is=-"),
        "ray tracing draw did not map shader groups:\n{draw}"
    );

    let trace_cases: [(&str, Option<u32>, &str, &str, &str); 6] = [
        (
            "ray-generation",
            None,
            "40",
            "80",
            "ray-generation launch 0,0,0",
        ),
        ("miss", Some(1), "44", "88", "miss launch 0,0,0"),
        ("miss", Some(2), "45", "90", "miss launch 0,0,0"),
        (
            "closest-hit",
            Some(3),
            "42",
            "84",
            "closest-hit launch 0,0,0",
        ),
        ("any-hit", Some(3), "43", "86", "any-hit launch 0,0,0"),
        ("callable", Some(4), "46", "92", "callable launch 0,0,0"),
    ];
    for (stage, group, first, second, invocation) in trace_cases {
        let mut arguments = vec![
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            stage,
            "--invocation",
            "0",
            "0",
            "0",
            "--validate",
        ];
        let group_arg = group.map(|group| group.to_string());
        if let Some(group) = group_arg.as_deref() {
            arguments.push("--group");
            arguments.push(group);
        }
        let trace = run_ok(&registry, &arguments, &format!("{stage} trace"));
        let group_text = group
            .map(|group| format!(" group {group}"))
            .unwrap_or_default();
        assert!(
            trace.contains("trace pipeline ")
                && trace.contains(&format!(
                    "stage {stage}{group_text} invocation {invocation}"
                ))
                && trace.contains(&format!("=> {first}"))
                && trace.contains(&format!("=> {second}"))
                && trace.contains("validate active messages=0"),
            "{stage} trace failed:\n{trace}"
        );
        let mut arguments = vec![
            "instrumentation",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--event",
            &event_arg,
            "--stage",
            stage,
            "--validate",
        ];
        if let Some(group) = group_arg.as_deref() {
            arguments.push("--group");
            arguments.push(group);
        }
        let instrumentation = run_ok(&registry, &arguments, &format!("{stage} instrumentation"));
        assert!(
            instrumentation.contains(&format!(
                "instrumentation frame {frame} event {} stage {stage}{group_text} pipeline ",
                trace_event.id.raw()
            )) && instrumentation.contains("blocks ")
                && instrumentation.contains("instructions ")
                && instrumentation.contains("validate active messages=0"),
            "{stage} instrumentation failed:\n{instrumentation}"
        );
    }
    let messages = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--validate",
        ],
        "ray tracing messages",
    );
    assert!(
        messages.contains(&format!("messages event={event_arg} pipeline="))
            && messages.contains("sites=6 count=7")
            && messages.contains("stage=ray generation")
            && messages.contains("text=\"raygen value=40 product=80\"")
            && messages.contains("text=\"miss-a value=44 product=88\"")
            && messages.contains("text=\"miss-b value=45 product=90\"")
            && messages.contains("text=\"closest-hit value=42 product=84\"")
            && messages.contains("text=\"any-hit value=43 product=86\"")
            && messages.contains("text=\"callable value=46 product=92\"")
            && messages.contains("validate active messages=0"),
        "ray tracing messages failed:\n{messages}"
    );
    let hit_messages = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--group",
            "3",
            "--validate",
        ],
        "hit group messages",
    );
    assert!(
        hit_messages.contains("group=3 sites=2 count=2")
            && hit_messages.contains("text=\"closest-hit value=42 product=84\"")
            && hit_messages.contains("text=\"any-hit value=43 product=86\"")
            && !hit_messages.contains("raygen value=40"),
        "hit group messages failed:\n{hit_messages}"
    );
    let shared_messages = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--group",
            "5",
            "--validate",
        ],
        "shared hit group messages",
    );
    assert!(
        shared_messages.contains("group=5 sites=1 count=1")
            && shared_messages.contains("text=\"closest-hit value=42 product=84\"")
            && !shared_messages.contains("any-hit"),
        "shared hit group isolation failed:\n{shared_messages}"
    );
    let closest_messages = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--group",
            "3",
            "--stage",
            "closest-hit",
            "--validate",
        ],
        "closest hit group messages",
    );
    assert!(
        closest_messages.contains("group=3 sites=1 count=1")
            && closest_messages.contains("text=\"closest-hit value=42 product=84\"")
            && !closest_messages.contains("any-hit"),
        "closest hit group messages failed:\n{closest_messages}"
    );
    let miss_messages = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "miss",
            "--group",
            "2",
            "--validate",
        ],
        "miss group messages",
    );
    assert!(
        miss_messages.contains("group=2 sites=1 count=1")
            && miss_messages.contains("text=\"miss-b value=45 product=90\"")
            && !miss_messages.contains("miss-a"),
        "miss group messages failed:\n{miss_messages}"
    );
    let ambiguous = lampas(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "miss",
            "--invocation",
            "0",
            "0",
            "0",
        ],
    );
    assert!(
        !ambiguous.status.success()
            && text(&ambiguous.stderr).contains("--group")
            && text(&ambiguous.stderr).contains("(1,2)"),
        "ambiguous miss trace did not require --group:\nstdout:{}\nstderr:{}",
        text(&ambiguous.stdout),
        text(&ambiguous.stderr)
    );
    let wrong_group = lampas(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "miss",
            "--group",
            "0",
            "--invocation",
            "0",
            "0",
            "0",
        ],
    );
    assert!(
        !wrong_group.status.success() && text(&wrong_group.stderr).contains("has no miss shader"),
        "ray generation group accepted a miss stage:\nstdout:{}\nstderr:{}",
        text(&wrong_group.stdout),
        text(&wrong_group.stderr)
    );
    let out_of_range = lampas(
        &registry,
        &[
            "instrumentation",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--event",
            &event_arg,
            "--stage",
            "miss",
            "--group",
            "9",
        ],
    );
    assert!(
        !out_of_range.status.success()
            && text(&out_of_range.stderr).contains("has no shader group 9"),
        "out of range shader group was accepted:\nstdout:{}\nstderr:{}",
        text(&out_of_range.stdout),
        text(&out_of_range.stderr)
    );

    let linked_pipeline = capture
        .objects
        .iter()
        .find_map(|entry| match &entry.object {
            lampas_model::vulkan::Object::RayTracingPipeline(pipeline)
                if !pipeline.libraries.is_empty() =>
            {
                Some(entry.id)
            }
            _ => None,
        })
        .expect("capture holds a linked ray tracing pipeline");
    let linked_event = model
        .events
        .iter()
        .find(|event| event.kind == EventKind::Dispatch && event.pipeline == Some(linked_pipeline))
        .expect("capture holds the linked ray tracing dispatch");
    let linked_event_arg = linked_event.id.raw().to_string();
    let linked_line = pipelines
        .lines()
        .find(|line| line.starts_with(&format!("{} rt ", linked_pipeline.raw())))
        .expect("pipelines lists the linked pipeline");
    assert!(
        linked_line.contains("groups=8[")
            && linked_line.contains("4:triangles:ch=5,ah=4,is=-")
            && linked_line.contains("5:triangles:ch=5,ah=-,is=-")
            && linked_line.contains("6:procedural:ch=7,ah=-,is=6")
            && linked_line.contains("7:procedural:ch=7,ah=4,is=6")
            && linked_line.contains("libraries=")
            && linked_line.contains("interface=4/8"),
        "linked ray tracing pipeline did not resolve library stages and groups:\n{linked_line}"
    );
    let linked_draw = run_ok(
        &registry,
        &[
            "draw",
            &capture_arg,
            &linked_event_arg,
            "--frame",
            &frame_arg,
        ],
        "linked ray tracing draw",
    );
    assert!(
        linked_draw.contains("rt stages=")
            && linked_draw.contains("groups=8[")
            && linked_draw.contains("6:procedural:ch=7,ah=-,is=6")
            && linked_draw.contains("7:procedural:ch=7,ah=4,is=6"),
        "linked ray tracing draw did not resolve library stages and groups:\n{linked_draw}"
    );

    let linked_trace_cases: [(&str, Option<u32>, &str, &str); 6] = [
        ("ray-generation", None, "50", "100"),
        ("miss", Some(1), "44", "88"),
        ("miss", Some(2), "45", "90"),
        ("closest-hit", Some(4), "42", "84"),
        ("closest-hit", Some(5), "42", "84"),
        ("closest-hit", Some(6), "48", "96"),
    ];
    for (stage, group, first, second) in linked_trace_cases {
        let mut arguments = vec![
            "trace",
            &capture_arg,
            &linked_event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            stage,
            "--invocation",
            "0",
            "0",
            "0",
            "--validate",
        ];
        let group_arg = group.map(|group| group.to_string());
        if let Some(group) = group_arg.as_deref() {
            arguments.push("--group");
            arguments.push(group);
        }
        let trace = run_ok(&registry, &arguments, &format!("linked {stage} trace"));
        let group_text = group
            .map(|group| format!(" group {group}"))
            .unwrap_or_default();
        assert!(
            trace.contains("trace pipeline ")
                && trace.contains(&format!("stage {stage}{group_text} invocation "))
                && trace.contains(&format!("=> {first}"))
                && trace.contains(&format!("=> {second}"))
                && trace.contains("validate active messages=0"),
            "linked {stage} trace failed:\n{trace}"
        );
    }
    let intersection_trace = run_ok(
        &registry,
        &[
            "trace",
            &capture_arg,
            &linked_event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "intersection",
            "--group",
            "6",
            "--invocation",
            "0",
            "0",
            "0",
            "--validate",
        ],
        "linked intersection trace",
    );
    assert!(
        intersection_trace
            .contains("stage intersection group 6 invocation intersection launch 0,0,0")
            && intersection_trace.contains("validate active messages=0"),
        "linked intersection trace failed:\n{intersection_trace}"
    );
    for (stage, group) in [
        ("intersection", 6),
        ("closest-hit", 5),
        ("closest-hit", 7),
        ("any-hit", 7),
    ] {
        let intersection = run_ok(
            &registry,
            &[
                "instrumentation",
                &capture_arg,
                "--frame",
                &frame_arg,
                "--event",
                &linked_event_arg,
                "--stage",
                stage,
                "--group",
                &group.to_string(),
                "--validate",
            ],
            &format!("linked {stage} instrumentation"),
        );
        assert!(
            intersection.contains(&format!(
                "instrumentation frame {frame} event {linked_event_arg} stage {stage} group {group} pipeline "
            )) && intersection.contains("blocks ")
                && intersection.contains("instructions ")
                && intersection.contains("validate active messages=0"),
            "linked {stage} instrumentation failed:\n{intersection}"
        );
    }
    let linked_messages = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &linked_event_arg,
            "--frame",
            &frame_arg,
            "--validate",
        ],
        "linked ray tracing messages",
    );
    assert!(
        linked_messages.contains(&format!(
            "messages event={linked_event_arg} pipeline={} sites=8 count=12",
            linked_pipeline.raw()
        )) && linked_messages.contains("text=\"linked-raygen value=50 product=100\"")
            && linked_messages.contains("text=\"intersection primitive=0\"")
            && linked_messages.contains("text=\"procedural-hit value=48 product=96\"")
            && linked_messages.contains("text=\"closest-hit value=42 product=84\"")
            && linked_messages.contains("text=\"any-hit value=43 product=86\"")
            && linked_messages.contains("text=\"miss-a value=44 product=88\"")
            && linked_messages.contains("text=\"miss-b value=45 product=90\"")
            && linked_messages.contains("text=\"callable value=46 product=92\"")
            && linked_messages.contains("validate active messages=0"),
        "linked ray tracing messages failed:\n{linked_messages}"
    );
    let procedural_messages = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &linked_event_arg,
            "--frame",
            &frame_arg,
            "--group",
            "6",
            "--validate",
        ],
        "linked procedural hit group messages",
    );
    assert!(
        procedural_messages.contains("group=6 sites=2 count=2")
            && procedural_messages.contains("text=\"intersection primitive=0\"")
            && procedural_messages.contains("text=\"procedural-hit value=48 product=96\"")
            && !procedural_messages.contains("any-hit")
            && !procedural_messages.contains("closest-hit value=42"),
        "linked procedural hit group isolation failed:\n{procedural_messages}"
    );
    let shared_messages = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &linked_event_arg,
            "--frame",
            &frame_arg,
            "--group",
            "7",
            "--validate",
        ],
        "linked shared procedural group messages",
    );
    assert!(
        shared_messages.contains("group=7 sites=3 count=3")
            && shared_messages.contains("text=\"intersection primitive=0\"")
            && shared_messages.contains("text=\"any-hit value=43 product=86\"")
            && shared_messages.contains("text=\"procedural-hit value=48 product=96\"")
            && !shared_messages.contains("closest-hit value=42"),
        "linked shared procedural group isolation failed:\n{shared_messages}"
    );
    let shared_triangle = run_ok(
        &registry,
        &[
            "messages",
            &capture_arg,
            &linked_event_arg,
            "--frame",
            &frame_arg,
            "--group",
            "5",
            "--validate",
        ],
        "linked shared triangle group messages",
    );
    assert!(
        shared_triangle.contains("group=5 sites=1 count=1")
            && shared_triangle.contains("text=\"closest-hit value=42 product=84\"")
            && !shared_triangle.contains("any-hit"),
        "linked shared triangle group isolation failed:\n{shared_triangle}"
    );
    let ambiguous_linked = lampas(
        &registry,
        &[
            "trace",
            &capture_arg,
            &linked_event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "miss",
            "--invocation",
            "0",
            "0",
            "0",
        ],
    );
    assert!(
        !ambiguous_linked.status.success()
            && text(&ambiguous_linked.stderr).contains("--group")
            && text(&ambiguous_linked.stderr).contains("(1,2)"),
        "linked ambiguous miss trace did not require --group:\nstdout:{}\nstderr:{}",
        text(&ambiguous_linked.stdout),
        text(&ambiguous_linked.stderr)
    );
    let linked_out_of_range = lampas(
        &registry,
        &[
            "messages",
            &capture_arg,
            &linked_event_arg,
            "--frame",
            &frame_arg,
            "--group",
            "9",
        ],
    );
    assert!(
        !linked_out_of_range.status.success()
            && text(&linked_out_of_range.stderr).contains("has no shader group 9"),
        "linked out of range shader group was accepted:\nstdout:{}\nstderr:{}",
        text(&linked_out_of_range.stdout),
        text(&linked_out_of_range.stderr)
    );
}
