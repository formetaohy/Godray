use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use godray_control::{Controller, TargetRecord, TargetState};

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("godray-{name}-{}-{sequence}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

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

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_string(out: &mut Vec<u8>, value: &str) {
    push_u32(out, value.len() as u32);
    out.extend_from_slice(value.as_bytes());
}

fn request(
    probe: bool,
    workspace: bool,
    arguments: &[&str],
    uploads: &[(&str, &[u8])],
    outputs: &[&str],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"GODRAYRL");
    push_u32(&mut out, 2);
    out.push(u8::from(!probe));
    if probe {
        return out;
    }
    out.push(u8::from(workspace));
    push_u32(&mut out, arguments.len() as u32);
    for argument in arguments {
        push_string(&mut out, argument);
    }
    push_u32(&mut out, uploads.len() as u32);
    for (marker, bytes) in uploads {
        push_string(&mut out, marker);
        push_u64(&mut out, bytes.len() as u64);
    }
    push_u32(&mut out, outputs.len() as u32);
    for marker in outputs {
        push_string(&mut out, marker);
    }
    push_u32(&mut out, 0);
    for (_, bytes) in uploads {
        out.extend_from_slice(bytes);
    }
    out
}

fn exchange_env(input: &[u8], environment: &[(&str, &str)]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_godray"))
        .arg("relay")
        .envs(environment.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

fn exchange(input: &[u8]) -> Vec<u8> {
    let output = exchange_env(input, &[]);
    assert!(
        output.status.success(),
        "relay failed: {}",
        text(&output.stderr)
    );
    output.stdout
}

fn reader(bytes: &[u8]) -> (u32, &[u8]) {
    let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    (version, &bytes[12..])
}

fn take_u32(bytes: &mut &[u8]) -> u32 {
    let value = u32::from_le_bytes(bytes[..4].try_into().unwrap());
    *bytes = &bytes[4..];
    value
}

fn take_u64(bytes: &mut &[u8]) -> u64 {
    let value = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    *bytes = &bytes[8..];
    value
}

fn take_bytes(bytes: &mut &[u8]) -> Vec<u8> {
    let length = take_u64(bytes) as usize;
    let value = bytes[..length].to_vec();
    *bytes = &bytes[length..];
    value
}

fn take_string(bytes: &mut &[u8]) -> String {
    let length = take_u32(bytes) as usize;
    let value = String::from_utf8(bytes[..length].to_vec()).unwrap();
    *bytes = &bytes[length..];
    value
}

#[test]
fn relay_probe_reports_version_and_environment() {
    let output = exchange(&request(true, false, &[], &[], &[]));
    assert_eq!(&output[..8], b"GODRAYRL");
    let (version, mut body) = reader(&output);
    assert_eq!(version, 2);
    assert_eq!(take_string(&mut body), godray_core::VERSION);
    let environment = take_bytes(&mut body);
    assert!(body.is_empty());
    assert!(!environment.is_empty());
}

#[test]
fn relay_summary_accepts_uploaded_capture_and_reports_errors() {
    let directory = TempDir::new("relay-summary");
    let capture = directory.path().join("capture.dray");
    write_capture(&capture);
    let bytes = std::fs::read(&capture).unwrap();
    let output = exchange(&request(
        false,
        true,
        &["summary", "remote-capture.dray"],
        &[("remote-capture.dray", &bytes)],
        &[],
    ));
    assert_eq!(&output[..8], b"GODRAYRL");
    let (version, mut body) = reader(&output);
    assert_eq!(version, 2);
    let status = i32::from_le_bytes(body[..4].try_into().unwrap());
    body = &body[4..];
    let stdout = String::from_utf8(take_bytes(&mut body)).unwrap();
    let stderr = String::from_utf8(take_bytes(&mut body)).unwrap();
    assert_eq!(status, 0, "summary failed: {stderr}");
    assert!(stderr.is_empty());
    assert!(
        stdout.contains("api Vulkan") && stdout.contains("frame 1"),
        "{stdout}"
    );
    assert_eq!(take_u32(&mut body), 0);
    assert_eq!(take_u32(&mut body), 0);
    assert!(body.is_empty());

    let output = exchange(&request(
        false,
        true,
        &["geometry", "remote-capture.dray", "999"],
        &[("remote-capture.dray", &bytes)],
        &[],
    ));
    let (_, mut body) = reader(&output);
    let status = i32::from_le_bytes(body[..4].try_into().unwrap());
    body = &body[4..];
    let stdout = String::from_utf8(take_bytes(&mut body)).unwrap();
    let stderr = String::from_utf8(take_bytes(&mut body)).unwrap();
    assert_eq!(status, 1);
    assert!(stdout.is_empty());
    assert!(stderr.contains("error "), "{stderr}");
    assert!(stderr.contains("999"), "{stderr}");
}

#[test]
fn relay_targets_runs_without_a_workspace() {
    let directory = TempDir::new("relay-targets");
    let registry = directory.path().join("targets");
    let output = exchange_env(
        &request(false, false, &["targets"], &[], &[]),
        &[("GODRAY_TARGET_DIR", registry.to_str().unwrap())],
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    let (_, mut body) = reader(&output.stdout);
    let status = i32::from_le_bytes(body[..4].try_into().unwrap());
    body = &body[4..];
    let stdout = String::from_utf8(take_bytes(&mut body)).unwrap();
    let stderr = String::from_utf8(take_bytes(&mut body)).unwrap();
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stdout, "targets 0\n");
    assert!(stderr.is_empty());
    assert_eq!(take_u32(&mut body), 0);
    assert_eq!(take_u32(&mut body), 0);
    assert!(body.is_empty());
}

#[test]
fn relay_capture_returns_the_capture_file_and_strips_the_workspace_path() {
    let directory = TempDir::new("relay-capture");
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
            log,
        },
    )
    .unwrap();
    let controller = Controller::start(target.clone()).unwrap();
    let input = request(
        false,
        true,
        &["capture", "--target", "app", "--out", "remote-frame.dray"],
        &[],
        &["remote-frame.dray"],
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_godray"))
        .arg("relay")
        .env("GODRAY_TARGET_DIR", &registry)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&input).unwrap();
    wait_until(|| controller.has_pending());
    let trigger = controller
        .try_claim(godray_control::TriggerApi::Vulkan)
        .expect("capture trigger must claim");
    assert!(trigger.path.ends_with("remote-frame.dray"));
    assert!(trigger.path.is_absolute(), "{}", trigger.path.display());
    write_capture(&trigger.path);
    let expected = std::fs::read(&trigger.path).unwrap();
    controller.finish(trigger.id, Ok(trigger.path.clone()));
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(&output.stdout[..8], b"GODRAYRL");
    let (version, mut body) = reader(&output.stdout);
    assert_eq!(version, 2);
    let status = i32::from_le_bytes(body[..4].try_into().unwrap());
    body = &body[4..];
    let stdout = String::from_utf8(take_bytes(&mut body)).unwrap();
    let stderr = String::from_utf8(take_bytes(&mut body)).unwrap();
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stdout, "capture remote-frame.dray\n");
    assert!(stderr.is_empty());
    assert_eq!(take_u32(&mut body), 1);
    assert_eq!(body[0], 1);
    body = &body[1..];
    assert_eq!(take_bytes(&mut body), expected);
    assert_eq!(take_u32(&mut body), 0);
    assert!(body.is_empty());
}
