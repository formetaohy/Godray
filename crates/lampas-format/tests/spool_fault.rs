use std::path::PathBuf;

use lampas_format::Error;
use lampas_format::chunk::ids;
use lampas_format::policy::Category;
use lampas_format::spool::{ChunkSpool, SpoolTarget};

fn unreachable_target() -> (PathBuf, SpoolTarget) {
    let path = std::env::temp_dir()
        .join("lampas-format-spool-fault-missing-directory")
        .join("capture.lampas");
    let target = SpoolTarget::beside(&path);
    (path, target)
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

#[test]
fn failed_spill_faults_the_spool_without_accounting_a_partial_record() {
    let (_path, target) = unreachable_target();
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
}

#[test]
fn faulted_spool_refuses_to_merge_or_write() {
    let (_path, target) = unreachable_target();
    let mut source = ChunkSpool::new(&target);
    assert!(
        source
            .push(
                ids::COMMAND,
                Category::Command,
                &incompressible(5 << 20, 0xabc)
            )
            .is_err()
    );
    assert!(source.is_faulted());

    let mut destination = ChunkSpool::new(&target);
    destination
        .push(ids::WARNING, Category::Metadata, b"kept")
        .unwrap();
    let merged = destination.merge(source);
    assert!(matches!(merged, Err(Error::StreamFaulted)));
    assert!(destination.is_faulted());

    let mut sink = Vec::new();
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    let written = destination.write_to(&mut sink, &mut hasher);
    assert!(matches!(written, Err(Error::StreamFaulted)));
    assert!(sink.is_empty());
}
