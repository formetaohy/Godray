use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_capture::{clear_failure, failure_path, publish_failure, read_failure};

fn scratch() -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "lampas-capture-failure-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn failure_journal_round_trips_and_cleans_up() {
    let directory = scratch();
    let output = directory.join("capture.lcap");
    assert_eq!(read_failure(&output).unwrap(), None);
    publish_failure(&output, "io: capture output exceeds the 1000 byte limit").unwrap();
    assert_eq!(
        read_failure(&output).unwrap().as_deref(),
        Some("io: capture output exceeds the 1000 byte limit")
    );
    assert!(failure_path(&output).is_file());
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    clear_failure(&output);
    assert_eq!(read_failure(&output).unwrap(), None);
    assert!(!failure_path(&output).exists());
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn failure_journal_replaces_an_existing_message() {
    let directory = scratch();
    let output = directory.join("capture.lcap");
    publish_failure(&output, "first").unwrap();
    publish_failure(&output, "second").unwrap();
    assert_eq!(read_failure(&output).unwrap().as_deref(), Some("second"));
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn empty_failure_journal_is_not_a_failure() {
    let directory = scratch();
    let output = directory.join("capture.lcap");
    std::fs::write(failure_path(&output), b"").unwrap();
    assert_eq!(read_failure(&output).unwrap(), None);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn failure_path_keeps_the_capture_name() {
    let path = failure_path(std::path::Path::new("capture.lcap"));
    assert_eq!(path, PathBuf::from("capture.lcap.failure"));
}
