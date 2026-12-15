use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use lampas_core::GraphicsApi;
use lampas_frame::Capture;
use lampas_minimize::scan::CapturePlan;
use lampas_minimize::{Error, Oracle, OracleKind, ProcessOracle, Verdict, minimize};

fn unique_path(name: &str) -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "lampas-minimize-guard-{name}-{}-{sequence}.lcap",
        std::process::id()
    ))
}

fn scratch_path(output: &Path) -> PathBuf {
    let mut base = output.as_os_str().to_owned();
    base.push(format!(".{}.scratch", std::process::id()));
    PathBuf::from(base)
}

fn plan(roots: Vec<u32>) -> CapturePlan {
    CapturePlan {
        capture: Capture::blank(GraphicsApi::Vulkan),
        frame: 0,
        roots,
        children: BTreeMap::new(),
        closures: BTreeMap::new(),
        units: vec![],
        structural: BTreeSet::new(),
        op_resources: BTreeSet::new(),
        frame_sequences: BTreeSet::new(),
    }
}

struct CountingOracle {
    verdict: Verdict,
    calls: usize,
}

impl Oracle for CountingOracle {
    fn test(&mut self, _candidate: &Path) -> Verdict {
        self.calls += 1;
        self.verdict
    }
}

#[test]
fn minimize_rejects_invalid_preconditions_without_consulting_the_oracle() {
    let input = unique_path("precondition-input");
    let output = unique_path("empty");
    let mut oracle = CountingOracle {
        verdict: Verdict::Holds,
        calls: 0,
    };
    let result = minimize(&plan(vec![]), &input, &output, &mut oracle);
    assert!(matches!(result, Err(Error::EmptyUniverse)));
    assert_eq!(oracle.calls, 0);
    assert!(!output.exists());
    let taken = unique_path("empty-taken");
    std::fs::write(&taken, b"taken").unwrap();
    let mut oracle = CountingOracle {
        verdict: Verdict::Holds,
        calls: 0,
    };
    let result = minimize(&plan(vec![]), &input, &taken, &mut oracle);
    assert!(matches!(result, Err(Error::EmptyUniverse)));
    assert_eq!(oracle.calls, 0);
    let _ = std::fs::remove_file(&taken);
    let existing = unique_path("existing");
    std::fs::write(&existing, b"taken").unwrap();
    let mut oracle = CountingOracle {
        verdict: Verdict::Holds,
        calls: 0,
    };
    let result = minimize(&plan(vec![1]), &input, &existing, &mut oracle);
    assert!(matches!(
        result,
        Err(Error::DestinationExists(ref path)) if path == &existing
    ));
    assert_eq!(oracle.calls, 0);
    let _ = std::fs::remove_file(&existing);
    for verdict in [Verdict::Fails, Verdict::Unknown] {
        let output = unique_path("never");
        let mut oracle = CountingOracle { verdict, calls: 0 };
        let result = minimize(&plan(vec![1, 2]), &input, &output, &mut oracle);
        assert!(matches!(result, Err(Error::NeverHeld)));
        assert_eq!(oracle.calls, 1);
        assert!(!output.exists());
        assert!(!scratch_path(&output).exists());
    }
}

fn shell(script: &str) -> (String, Vec<String>) {
    if cfg!(windows) {
        ("cmd".to_owned(), vec!["/C".to_owned(), script.to_owned()])
    } else {
        ("sh".to_owned(), vec!["-c".to_owned(), script.to_owned()])
    }
}

#[cfg(windows)]
fn sleeping_shell() -> (String, Vec<String>) {
    (
        "powershell".to_owned(),
        vec![
            "-NoProfile".to_owned(),
            "-Command".to_owned(),
            "Start-Sleep -Seconds 30".to_owned(),
        ],
    )
}

#[cfg(unix)]
fn sleeping_shell() -> (String, Vec<String>) {
    ("sleep".to_owned(), vec!["30".to_owned()])
}

#[test]
fn process_oracle_maps_shell_statuses_spawn_failures_and_timeouts() {
    let candidate = Path::new("ignored");
    for (script, expected) in [("exit 0", Verdict::Holds), ("exit 7", Verdict::Fails)] {
        let (program, arguments) = shell(script);
        let mut oracle = ProcessOracle::new(OracleKind::Shell { program, arguments });
        assert_eq!(oracle.test(candidate), expected);
    }
    let mut missing = ProcessOracle::new(OracleKind::Shell {
        program: "lampas-missing-oracle-program".to_owned(),
        arguments: Vec::new(),
    });
    assert_eq!(missing.test(candidate), Verdict::Unknown);
    let (program, arguments) = sleeping_shell();
    let mut hung = ProcessOracle::new(OracleKind::Shell { program, arguments })
        .with_timeout(Duration::from_millis(500));
    let started = Instant::now();
    assert_eq!(hung.calibrate(candidate), Verdict::Unknown);
    assert!(started.elapsed() < Duration::from_secs(10));
}
