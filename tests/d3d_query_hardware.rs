#![cfg(target_os = "windows")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_model::ContentStage;
use lampas_model::direct3d as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-query-hardware-{name}-{}",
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

fn launch(registry: &Path, name: &str, probe: &Path) -> Result<Target, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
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
    reason.contains("device:")
        || reason.contains("probe error:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
}

fn query_ends(frame: &lampas_direct3d::file::Frame) -> BTreeMap<u32, (u32, u32)> {
    let mut ends = BTreeMap::new();
    let mut event = 0u32;
    for submission in &frame.submissions {
        let md::Submission::Execute { commands, .. } = submission else {
            continue;
        };
        for command in commands {
            event += 1;
            if let md::Command::EndQuery {
                query_type, index, ..
            } = command
            {
                ends.insert(event, (*query_type, *index));
            }
        }
    }
    ends
}

fn assert_results(
    capture: &lampas_direct3d::file::Capture,
    frame_number: u32,
    verify_buffer: bool,
) -> Vec<u32> {
    let frame = capture
        .frames
        .get(&frame_number)
        .unwrap_or_else(|| panic!("frame {frame_number} is missing"));
    let ends = query_ends(frame);
    let mut results: Vec<_> = frame.query_results.iter().collect();
    results.sort_by_key(|result| result.index);
    assert_eq!(
        results.len(),
        4,
        "frame {frame_number} must hold four query results"
    );
    for (index, result) in results.iter().enumerate() {
        assert_eq!(result.query_type, md::query::QUERY_TYPE_TIMESTAMP);
        assert_eq!(result.index as usize, index);
        assert_eq!(result.counters, 1);
        assert_eq!(result.values.len(), 1);
        let expected = ends
            .get(&result.event)
            .unwrap_or_else(|| panic!("query result event {} is not an EndQuery", result.event));
        assert_eq!(
            *expected,
            (result.query_type, result.index),
            "result index {index} maps to the wrong EndQuery event"
        );
    }
    let values: Vec<u64> = results.iter().map(|result| result.values[0]).collect();
    assert!(
        values.windows(2).all(|pair| pair[1] >= pair[0]),
        "frame {frame_number} timestamps must be ordered: {values:?}"
    );
    let buffer = capture
        .resources
        .values()
        .find(|resource| {
            matches!(&resource.resource.kind, md::ResourceKind::Buffer { size } if *size == 4096)
        })
        .expect("query readback buffer is captured");
    let content = capture.content(frame_number, buffer.id, ContentStage::End);
    if verify_buffer {
        let content = content.expect("readback buffer end content is captured");
        let expected = [
            u64::from_le_bytes(content[0..8].try_into().unwrap()),
            u64::from_le_bytes(content[8..16].try_into().unwrap()),
            u64::from_le_bytes(content[256..264].try_into().unwrap()),
            u64::from_le_bytes(content[264..272].try_into().unwrap()),
        ];
        assert_eq!(
            values, expected,
            "frame {frame_number} query results must match the readback buffer contents"
        );
    }
    let events: Vec<u32> = results.iter().map(|result| result.event).collect();
    events
}

#[test]
fn query_heap_cpu_timeline_and_minimize_hardware() {
    let directory = TempDir::new("timeline");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_query_probe"));
    let target = match launch(&registry, "query-timeline", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 query hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("query probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("query.lcap");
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
            eprintln!("skipping Direct3D 12 query hardware test: {reason}");
            return;
        }
        panic!("query capture failed: {reason}");
    }
    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("query capture load failed: {error}"));
    assert_eq!(capture.query_heaps.len(), 1, "capture holds one query heap");
    let heap = capture
        .query_heaps
        .values()
        .next()
        .expect("query heap descriptor exists");
    assert_eq!(heap.count, 4);
    assert_eq!(heap.query_type, 1);
    let frames: Vec<u32> = capture.frame_indices().into_iter().take(2).collect();
    assert_eq!(frames.len(), 2, "capture holds two frames");
    let mut original_events = Vec::new();
    for &frame in &frames {
        let events = assert_results(&capture, frame, true);
        original_events.push(events.clone());
        let frame_arg = frame.to_string();
        let output = lampas(&registry, &["timing", &capture_arg, "--frame", &frame_arg]);
        let stdout = text(&output.stdout);
        let stderr = text(&output.stderr);
        assert!(
            output.status.success(),
            "timing failed for frame {frame}:\nstdout:{stdout}\nstderr:{stderr}"
        );
        assert!(stdout.contains("timestamp-frequency "), "{stdout}");
        assert!(!stdout.contains("timestamp-frequency 0\n"), "{stdout}");
        assert!(stdout.contains("timestamps 4\n"), "{stdout}");
        assert!(stdout.contains("queries 4\n"), "{stdout}");
        for event in &events {
            assert!(
                stdout.contains(&format!("\n{event} ")),
                "timing output lacks sample for event {event}:\n{stdout}"
            );
        }
    }

    let frame = frames[0];
    let frame_arg = frame.to_string();
    let minimized_path = directory.path().join("minimized.lcap");
    let minimized_arg = minimized_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &[
            "minimize",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--out",
            &minimized_arg,
            "--property",
            "identical",
        ],
    );
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(
        output.status.success(),
        "query minimize failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    let minimized = lampas_direct3d::file::Capture::load(
        &minimized_path,
        lampas_format::Verification::Complete,
    )
    .unwrap_or_else(|error| panic!("minimized capture load failed: {error}"));
    let minimized_frames = minimized.frame_indices();
    assert_eq!(minimized_frames, vec![frame]);
    let original_commands = capture.frames[&frame].commands().count();
    let minimized_commands = minimized.frames[&frame].commands().count();
    assert!(
        minimized_commands < original_commands,
        "minimize must drop query probe actions: {minimized_commands} of {original_commands} commands remain"
    );
    let minimized_events = assert_results(&minimized, frame, false);
    assert_ne!(
        minimized_events, original_events[0],
        "minimization must remap query result events"
    );
    let output = lampas(&registry, &["replay", &minimized_arg, "--validate"]);
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    assert!(
        output.status.success(),
        "minimized query replay failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains("compare identical"),
        "minimized query replay is not identical:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains("validation errors 0"),
        "minimized query replay raised validation errors:\nstdout:{stdout}\nstderr:{stderr}"
    );
}
