use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-session-process-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        for name in ["alpha", "beta"] {
            let _ = lampas(self.path(), &["session", "stop", name]);
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn lampas(directory: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(arguments)
        .env("LAMPAS_SESSION_DIR", directory)
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn write_capture(path: &Path) {
    use lampas_core::GraphicsApi;
    use lampas_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};
    use lampas_model::Record;
    let target = SpoolTarget::beside(path);
    let mut objects = ChunkSpool::new(&target);
    let environment =
        lampas_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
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
    lampas_format::write(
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

#[test]
fn cross_process_sessions_reuse_cache_isolate_state_and_serve_concurrent_clients() {
    let directory = TempDir::new("sessions");
    let capture = directory.path().join("capture with space.lcap");
    write_capture(&capture);
    let sessions = directory.path().join("sessions");
    let capture_text = capture.display().to_string();
    let started = lampas(&sessions, &["session", "start", "--name", "alpha"]);
    assert!(started.status.success(), "{}", text(&started.stderr));
    assert!(
        text(&started.stdout).contains("session alpha pid "),
        "{}",
        text(&started.stdout)
    );
    let started = lampas(&sessions, &["session", "start", "--name", "beta"]);
    assert!(started.status.success(), "{}", text(&started.stderr));
    let list = lampas(&sessions, &["session", "list"]);
    assert!(list.status.success(), "{}", text(&list.stderr));
    let listing = text(&list.stdout);
    assert!(listing.contains("session alpha pid "), "{listing}");
    assert!(listing.contains("session beta pid "), "{listing}");

    let summary = lampas(
        &sessions,
        &["session", "run", "alpha", "summary", &capture_text],
    );
    assert!(summary.status.success(), "{}", text(&summary.stderr));
    assert!(
        text(&summary.stdout).contains("api Vulkan"),
        "{}",
        text(&summary.stdout)
    );
    let loaded = lampas(&sessions, &["session", "run", "alpha", "loaded"]);
    assert!(loaded.status.success(), "{}", text(&loaded.stderr));
    let canonical = std::fs::canonicalize(&capture).unwrap();
    assert!(
        text(&loaded.stdout).contains(&canonical.display().to_string()),
        "{}",
        text(&loaded.stdout)
    );
    let other = lampas(&sessions, &["session", "run", "beta", "loaded"]);
    assert!(other.status.success(), "{}", text(&other.stderr));
    assert!(
        !text(&other.stdout).contains(&canonical.display().to_string()),
        "{}",
        text(&other.stdout)
    );

    let mut attach = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["session", "attach", "alpha"])
        .env("LAMPAS_SESSION_DIR", &sessions)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    attach
        .stdin
        .take()
        .unwrap()
        .write_all(b"loaded\nexit\n")
        .unwrap();
    let attached = attach.wait_with_output().unwrap();
    assert!(!attached.status.success());
    let alive = lampas(&sessions, &["session", "run", "alpha", "loaded"]);
    assert!(alive.status.success(), "{}", text(&alive.stderr));

    let capture_for_thread = capture_text.clone();
    let sessions_for_thread = sessions.clone();
    let summary_thread = std::thread::spawn(move || {
        lampas(
            &sessions_for_thread,
            &["session", "run", "alpha", "summary", &capture_for_thread],
        )
    });
    let sessions_for_loaded = sessions.clone();
    let loaded_thread = std::thread::spawn(move || {
        lampas(&sessions_for_loaded, &["session", "run", "alpha", "loaded"])
    });
    let summary = summary_thread.join().unwrap();
    let loaded = loaded_thread.join().unwrap();
    assert!(summary.status.success(), "{}", text(&summary.stderr));
    assert!(
        text(&summary.stdout).contains("api Vulkan"),
        "{}",
        text(&summary.stdout)
    );
    assert!(loaded.status.success(), "{}", text(&loaded.stderr));
    assert!(
        text(&loaded.stdout).contains(&canonical.display().to_string()),
        "{}",
        text(&loaded.stdout)
    );
    assert!(
        !text(&loaded.stdout).contains("api Vulkan"),
        "{}",
        text(&loaded.stdout)
    );

    let failed = lampas(
        &sessions,
        &[
            "session",
            "run",
            "alpha",
            "summary",
            &capture_text,
            "--frame",
            "9",
        ],
    );
    assert_eq!(failed.status.code(), Some(1), "{}", text(&failed.stderr));
    assert!(
        text(&failed.stdout).contains("error:"),
        "{}",
        text(&failed.stdout)
    );

    for name in ["alpha", "beta"] {
        let stopped = lampas(&sessions, &["session", "stop", name]);
        assert!(stopped.status.success(), "{}", text(&stopped.stderr));
        assert!(
            text(&stopped.stdout).contains(&format!("session {name} stopped")),
            "{}",
            text(&stopped.stdout)
        );
    }
    let empty = lampas(&sessions, &["session", "list"]);
    assert!(empty.status.success(), "{}", text(&empty.stderr));
    assert!(
        text(&empty.stdout).contains("sessions 0"),
        "{}",
        text(&empty.stdout)
    );
    let missing = lampas(&sessions, &["session", "run", "alpha", "loaded"]);
    assert!(!missing.status.success());
}
