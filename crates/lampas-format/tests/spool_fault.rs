use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::GraphicsApi;
use lampas_format::Error;
use lampas_format::chunk::ids;
use lampas_format::policy::Category;
use lampas_format::section::SectionKind;
use lampas_format::spool::{ChunkSpool, SpoolTarget};
use lampas_format::{Section, write};

fn unreachable_target(name: &str) -> SpoolTarget {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir()
        .join(format!(
            "lampas-format-spool-fault-missing-{name}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ))
        .join("capture.lampas");
    SpoolTarget::beside(&path)
}

fn incompressible(bytes: usize, seed: u64) -> Vec<u8> {
    let mut state = seed | 1;
    let mut data = Vec::with_capacity(bytes);
    while data.len() < bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        data.extend_from_slice(&state.to_le_bytes());
    }
    data.truncate(bytes);
    data
}

fn faulted_spool(name: &str, seed: u64) -> ChunkSpool {
    let target = unreachable_target(name);
    let mut spool = ChunkSpool::new(&target);
    assert!(
        spool
            .push(
                ids::COMMAND,
                Category::Command,
                &incompressible(5 << 20, seed)
            )
            .is_err()
    );
    assert!(spool.is_faulted());
    spool
}

#[test]
fn failed_spill_faults_the_spool_and_never_publishes_a_capture() {
    let target = unreachable_target("record");
    let mut spool = ChunkSpool::new(&target);
    spool
        .push(ids::WARNING, Category::Metadata, b"header")
        .unwrap();
    let healthy_len = spool.len();
    assert_eq!(spool.chunk_count(), 1);
    let payload = incompressible(5 << 20, 0x5eed);
    let failure = spool.push(ids::COMMAND, Category::Command, &payload);
    assert!(matches!(failure, Err(Error::Io(_))));
    assert!(spool.is_faulted());
    assert_eq!(spool.chunk_count(), 1);
    assert_eq!(spool.len(), healthy_len);
    let refused = spool.push(ids::WARNING, Category::Metadata, b"later");
    assert!(matches!(refused, Err(Error::StreamFaulted)));
    assert_eq!(spool.chunk_count(), 1);
    assert_eq!(spool.len(), healthy_len);

    let source = faulted_spool("source", 0xabc);
    let mut destination = ChunkSpool::new(&unreachable_target("destination"));
    destination
        .push(ids::WARNING, Category::Metadata, b"kept")
        .unwrap();
    assert!(matches!(
        destination.merge(source),
        Err(Error::StreamFaulted)
    ));
    assert!(destination.is_faulted());
    let mut sink = Vec::new();
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    assert!(matches!(
        destination.write_to(&mut sink, &mut hasher),
        Err(Error::StreamFaulted)
    ));
    assert!(sink.is_empty());

    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let directory: PathBuf = std::env::temp_dir().join(format!(
        "lampas-format-fault-write-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let destination = directory.join("capture.lampas");
    let spool = faulted_spool("section", 0x7);
    let sections = [Section {
        kind: SectionKind::Contents,
        spool: &spool,
    }];
    assert!(matches!(
        write(&destination, GraphicsApi::Vulkan, &sections),
        Err(Error::StreamFaulted)
    ));
    assert!(!destination.exists());
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    std::fs::remove_dir_all(directory).unwrap();
}
