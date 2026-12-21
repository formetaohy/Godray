#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_model::direct3d11 as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d11-workgroup-trace-hardware-{name}-{}",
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

fn launch(registry: &Path, name: &str, shaders: &Path) -> Result<Target, String> {
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d11_trace_probe"));
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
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
            return Err(format!(
                "target {name} never appeared:\n{}",
                output_log(registry, name).unwrap_or_default()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("unsupported")
        || reason.contains("device:")
        || reason.contains("probe error:")
        || reason.contains("launch failed")
        || reason.contains("not running")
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
fn direct3d11_dxbc_workgroup_trace_reports_shared_memory_atomics_and_barriers_hardware() {
    let directory = TempDir::new("probe");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let shaders = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures");
    let target = match launch(&registry, "d3d11-trace-probe", &shaders) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 11 workgroup trace hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("Direct3D 11 trace probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("trace.lcap");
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
            eprintln!("skipping Direct3D 11 workgroup trace hardware test: {reason}");
            return;
        }
        panic!("Direct3D 11 workgroup trace capture failed: {reason}");
    }
    drop(target);
    let capture =
        lampas_direct3d::d3d11::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap();
    let frame = capture
        .frame_indices()
        .into_iter()
        .next()
        .expect("capture holds a frame");
    let event = capture
        .frames
        .get(&frame)
        .expect("capture frame exists")
        .commands
        .iter()
        .enumerate()
        .find_map(|(index, command)| match command {
            md::Command::Dispatch { .. } => Some(index as u32 + 1),
            _ => None,
        })
        .expect("capture holds the compute dispatch");
    let frame_arg = frame.to_string();
    let event_arg = event.to_string();
    let report_path = registry.join("workgroup-report.json");
    let report_arg = report_path.to_string_lossy().into_owned();
    let report_note = run_ok(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "compute",
            "--workgroup",
            "0",
            "0",
            "0",
            "--out",
            &report_arg,
        ],
        "Direct3D 11 workgroup trace export",
    );
    assert!(report_note.contains("wrote "), "{report_note}");
    let trace_json = std::fs::read_to_string(&report_path).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&trace_json).unwrap();
    assert_eq!(parsed["stage"], "compute");
    assert_eq!(parsed["workgroup"], serde_json::json!([0, 0, 0]));
    assert!(parsed.get("invocation").is_none(), "{trace_json}");
    let simulation = &parsed["simulation"];
    let invocations: Vec<u64> = simulation["invocations"]
        .as_array()
        .expect("simulation invocations")
        .iter()
        .map(|value| value.as_u64().unwrap())
        .collect();
    assert_eq!(invocations, (0..32).collect::<Vec<_>>(), "{trace_json}");
    assert_eq!(simulation["consistent"], true, "{trace_json}");
    let phases = simulation["phases"].as_array().unwrap();
    assert!(phases.len() >= 2, "{trace_json}");
    let barrier_total: usize = phases
        .iter()
        .map(|phase| phase["barriers"].as_array().unwrap().len())
        .sum();
    assert_eq!(barrier_total, 64, "{trace_json}");

    let records = parsed["records"].as_array().unwrap();
    let mut shared_stores = 0usize;
    let mut shared_reads = 0usize;
    let mut shared_atomics = 0usize;
    let mut barriers = 0usize;
    let mut saw_invocation: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
    for record in records {
        let invocation = record["invocation"].as_u64().expect("record invocation");
        saw_invocation.insert(invocation);
        if record["memory"] == "workgroup" {
            match record["access"].as_str() {
                Some("write") => {
                    shared_stores += 1;
                    let values = record["values"].as_array().unwrap();
                    assert_eq!(values.len(), 1, "{record}");
                    assert_eq!(
                        values[0].as_u64().unwrap(),
                        invocation + 1,
                        "shared store value must belong to its invocation: {record}"
                    );
                }
                Some("read") => shared_reads += 1,
                Some("atomic") => shared_atomics += 1,
                _ => {}
            }
        }
        if record["barrier"] == "control" {
            barriers += 1;
        }
    }
    assert_eq!(saw_invocation.len(), 32, "every invocation must be traced");
    assert_eq!(
        shared_stores, 32,
        "each invocation writes shared memory once"
    );
    assert_eq!(
        shared_reads, 33,
        "shared reads include the thread 0 re-read"
    );
    assert_eq!(
        shared_atomics, 32,
        "each invocation updates shared memory atomically"
    );
    assert_eq!(barriers, 64, "each invocation executes two barriers");

    let trace_text = run_ok(
        &registry,
        &[
            "trace",
            &capture_arg,
            &event_arg,
            "--frame",
            &frame_arg,
            "--stage",
            "compute",
            "--workgroup",
            "0",
            "0",
            "0",
        ],
        "Direct3D 11 workgroup trace text",
    );
    let header = trace_text.lines().next().unwrap();
    assert!(
        header.contains("scope workgroup=0,0,0 invocations 32") && header.contains("phases "),
        "{header}"
    );
    assert!(trace_text.contains("barrier control"), "{trace_text}");
}
