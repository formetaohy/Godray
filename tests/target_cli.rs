#[path = "support/common.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use godray_control::{Controller, TargetRecord, TargetState, Trigger};
use support::{TempDir, godray, text};

fn write_capture(path: &Path) {
    use godray_core::GraphicsApi;
    use godray_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};
    use godray_model::Record;

    let target = SpoolTarget::beside(path);
    let mut objects = ChunkSpool::new(&target);
    let environment =
        godray_model::Record::CaptureEnvironment(godray_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    let contents = ChunkSpool::new(&target);
    let recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    frames
        .push(
            ids::FRAME_BEGIN,
            Category::Metadata,
            &Record::FrameBegin(1).encode().unwrap(),
        )
        .unwrap();
    frames
        .push(
            ids::FRAME_END,
            Category::Metadata,
            &Record::FrameEnd(1).encode().unwrap(),
        )
        .unwrap();
    godray_format::write(
        path,
        GraphicsApi::Vulkan,
        &[
            Section {
                kind: SectionKind::Objects,
                spool: &objects,
            },
            Section {
                kind: SectionKind::Contents,
                spool: &contents,
            },
            Section {
                kind: SectionKind::Recordings,
                spool: &recordings,
            },
            Section {
                kind: SectionKind::Frames,
                spool: &frames,
            },
        ],
    )
    .unwrap();
}

fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "condition timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn capture_trigger_claims_request_writes_result_and_rearms_after_capture() {
    let directory = TempDir::new("handshake");
    let registry = directory.path().join("targets");
    let target = godray_control::target_directory(&registry, "app");
    std::fs::create_dir_all(&target).unwrap();
    let log = target.join("output.log");
    godray_control::write_status(&target, &TargetState::Armed).unwrap();
    godray_control::write_target(
        &target,
        &TargetRecord {
            name: "app".to_owned(),
            pid: std::process::id(),
            started: godray_control::process_start_time(std::process::id()).unwrap_or(0),
            log: log.clone(),
        },
    )
    .unwrap();
    let controller = Controller::start(target.clone()).unwrap();
    let out = directory.path().join("frame.godray");
    let child = Command::new(env!("CARGO_BIN_EXE_godray"))
        .args([
            "capture",
            "--target",
            "app",
            "--out",
            out.to_str().unwrap(),
            "--skip",
            "2",
            "--frames",
            "2",
            "--timeout",
            "5",
        ])
        .env("GODRAY_TARGET_DIR", &registry)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_until(|| controller.has_pending());
    let trigger = controller
        .try_claim(godray_control::TriggerApi::Vulkan)
        .expect("trigger must claim");
    assert_eq!(trigger.path, out);
    assert_eq!(trigger.skip, 2);
    assert_eq!(trigger.frames, 2);
    assert_eq!(trigger.max_bytes, None);
    assert_eq!(godray_control::read_status(&target), TargetState::Capturing);
    write_capture(&trigger.path);
    controller.finish(trigger.id, Ok(trigger.path.clone()));
    let captured = child.wait_with_output().unwrap();
    assert!(captured.status.success(), "{}", text(&captured.stderr));
    assert!(
        text(&captured.stdout).contains(&format!("capture {}", out.display())),
        "{}",
        text(&captured.stdout)
    );
    assert_eq!(godray_control::read_status(&target), TargetState::Captured);

    let targets = godray(&registry, &["targets"]);
    assert!(targets.status.success(), "{}", text(&targets.stderr));
    let listing = text(&targets.stdout);
    assert!(listing.contains("target app pid "), "{listing}");
    assert!(listing.contains("state captured"), "{listing}");
    assert!(
        listing.contains(&format!("log {}", log.display())),
        "{listing}"
    );
    assert!(listing.contains("targets 1"), "{listing}");

    let second = godray(
        &registry,
        &[
            "capture",
            "--target",
            "app",
            "--out",
            out.to_str().unwrap(),
            "--timeout",
            "1",
        ],
    );
    assert_eq!(second.status.code(), Some(1));
    assert!(
        text(&second.stderr).contains("already captured"),
        "{}",
        text(&second.stderr)
    );

    let armed = godray(&registry, &["arm", "--target", "app"]);
    assert!(armed.status.success(), "{}", text(&armed.stderr));
    assert_eq!(text(&armed.stdout), "arm app\n");
    assert_eq!(godray_control::read_status(&target), TargetState::Armed);
    assert_eq!(
        godray(&registry, &["arm", "--target", "app"]).status.code(),
        Some(1)
    );

    let again = godray(
        &registry,
        &[
            "capture",
            "--target",
            "app",
            "--out",
            out.to_str().unwrap(),
            "--timeout",
            "5",
        ],
    );
    assert_eq!(again.status.code(), Some(1));
    assert!(
        text(&again.stderr).contains("exists:"),
        "{}",
        text(&again.stderr)
    );
    let other = directory.path().join("later.godray");
    let child = Command::new(env!("CARGO_BIN_EXE_godray"))
        .args([
            "capture",
            "--target",
            "app",
            "--out",
            other.to_str().unwrap(),
            "--timeout",
            "5",
        ])
        .env("GODRAY_TARGET_DIR", &registry)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_until(|| controller.has_pending());
    let trigger = controller
        .try_claim(godray_control::TriggerApi::Vulkan)
        .expect("second trigger must claim");
    assert_eq!(trigger.path, other);
    assert_eq!(godray_control::read_status(&target), TargetState::Capturing);
    write_capture(&trigger.path);
    controller.finish(trigger.id, Ok(trigger.path.clone()));
    let captured = child.wait_with_output().unwrap();
    assert!(captured.status.success(), "{}", text(&captured.stderr));
    assert!(text(&captured.stdout).contains(&format!("capture {}", other.display())));
    assert_eq!(godray_control::read_status(&target), TargetState::Captured);
}

#[test]
fn capture_timeout_removes_request_and_reports_error() {
    let directory = TempDir::new("timeout");
    let registry = directory.path().join("targets");
    let target = godray_control::target_directory(&registry, "idle");
    std::fs::create_dir_all(&target).unwrap();
    godray_control::write_status(&target, &TargetState::Armed).unwrap();
    godray_control::write_target(
        &target,
        &TargetRecord {
            name: "idle".to_owned(),
            pid: std::process::id(),
            started: godray_control::process_start_time(std::process::id()).unwrap_or(0),
            log: target.join("output.log"),
        },
    )
    .unwrap();
    let out = directory.path().join("frame.godray");
    let captured = godray(
        &registry,
        &[
            "capture",
            "--target",
            "idle",
            "--out",
            out.to_str().unwrap(),
            "--timeout",
            "1",
        ],
    );
    assert_eq!(captured.status.code(), Some(1));
    assert!(
        text(&captured.stderr).contains("timed out"),
        "{}",
        text(&captured.stderr)
    );
    assert!(!target.join(godray_control::REQUEST_FILE).exists());
    assert!(!out.exists());
}

struct ProcessCleanup {
    registry: PathBuf,
    name: String,
}

impl Drop for ProcessCleanup {
    fn drop(&mut self) {
        let _ = godray(&self.registry, &["stop", "--target", &self.name]);
    }
}

#[test]
fn launch_lists_armed_target_and_stop_terminates_it() {
    let directory = TempDir::new("launch");
    let registry = directory.path().join("targets");
    let dummy_library = directory.path().join("layer.dll");
    std::fs::write(&dummy_library, b"stub").unwrap();
    let log = directory.path().join("app.log");
    let (program, arguments): (&str, &[&str]) = if cfg!(windows) {
        ("ping", &["-n", "30", "127.0.0.1"])
    } else {
        ("sleep", &["30"])
    };
    let mut launch_arguments = vec![
        "launch",
        "--name",
        "sleeper",
        "--apis",
        "vulkan",
        "--log",
        log.to_str().unwrap(),
        "--",
        program,
    ];
    launch_arguments.extend_from_slice(arguments);
    let launched = Command::new(env!("CARGO_BIN_EXE_godray"))
        .args(&launch_arguments)
        .env("GODRAY_TARGET_DIR", &registry)
        .env("GODRAY_LAYER_LIBRARY", &dummy_library)
        .output()
        .unwrap();
    assert!(launched.status.success(), "{}", text(&launched.stderr));
    let output = text(&launched.stdout);
    assert!(output.starts_with("launch sleeper pid "), "{output}");
    let pid: u32 = output.split_whitespace().nth(3).unwrap().parse().unwrap();
    let _cleanup = ProcessCleanup {
        registry: registry.clone(),
        name: "sleeper".to_owned(),
    };

    let targets = godray(&registry, &["targets"]);
    assert!(targets.status.success(), "{}", text(&targets.stderr));
    let listing = text(&targets.stdout);
    assert!(
        listing.contains(&format!("target sleeper pid {pid} state armed log")),
        "{listing}"
    );
    assert!(
        listing.contains(&format!("log {}", log.display())),
        "{listing}"
    );

    let duplicate = Command::new(env!("CARGO_BIN_EXE_godray"))
        .args(&launch_arguments)
        .env("GODRAY_TARGET_DIR", &registry)
        .env("GODRAY_LAYER_LIBRARY", &dummy_library)
        .output()
        .unwrap();
    assert_eq!(duplicate.status.code(), Some(1));
    assert!(
        text(&duplicate.stderr).contains("already running"),
        "{}",
        text(&duplicate.stderr)
    );

    let out = directory.path().join("frame.godray");
    let timed_out = godray(
        &registry,
        &[
            "capture",
            "--target",
            "sleeper",
            "--out",
            out.to_str().unwrap(),
            "--timeout",
            "1",
        ],
    );
    assert_eq!(timed_out.status.code(), Some(1));
    assert!(
        text(&timed_out.stderr).contains("timed out"),
        "{}",
        text(&timed_out.stderr)
    );

    let stopped = godray(
        &registry,
        &["stop", "--target", "sleeper", "--timeout", "2"],
    );
    assert!(stopped.status.success(), "{}", text(&stopped.stderr));
    assert!(
        text(&stopped.stdout).contains(&format!("stop sleeper pid {pid}")),
        "{}",
        text(&stopped.stdout)
    );
    wait_until(|| !godray_control::process_alive(pid));
    let targets = godray(&registry, &["targets"]);
    assert!(targets.status.success(), "{}", text(&targets.stderr));
    assert!(
        text(&targets.stdout).contains("targets 0"),
        "{}",
        text(&targets.stdout)
    );
}

#[test]
fn launch_requires_program_and_control_rejects_invalid_trigger() {
    let directory = TempDir::new("invalid");
    let registry = directory.path().join("targets");
    let dummy_library = directory.path().join("layer.dll");
    std::fs::write(&dummy_library, b"stub").unwrap();
    let launched = Command::new(env!("CARGO_BIN_EXE_godray"))
        .args(["launch", "--name", "bad"])
        .env("GODRAY_TARGET_DIR", &registry)
        .env("GODRAY_LAYER_LIBRARY", &dummy_library)
        .output()
        .unwrap();
    assert_eq!(launched.status.code(), Some(2));
    let target = godray_control::target_directory(&registry, "probe");
    std::fs::create_dir_all(&target).unwrap();
    godray_control::write_status(&target, &TargetState::Armed).unwrap();
    let controller = Controller::start(target.clone()).unwrap();
    let mut bytes = Trigger {
        id: 9,
        path: directory.path().join("x.godray"),
        api: None,
        skip: 0,
        frames: 0,
        max_bytes: None,
    }
    .encode();
    bytes.clear();
    std::fs::write(target.join(godray_control::REQUEST_FILE), bytes).unwrap();
    wait_until(|| controller.has_pending());
    let trigger = controller.try_claim(godray_control::TriggerApi::Vulkan);
    assert!(trigger.is_none());
    assert!(matches!(
        godray_control::read_status(&target),
        TargetState::Failed(_)
    ));
}
