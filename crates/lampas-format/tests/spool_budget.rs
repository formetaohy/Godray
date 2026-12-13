use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_format::Error;
use lampas_format::chunk::ids;
use lampas_format::policy::Category;
use lampas_format::spool::{ChunkSpool, SpoolTarget};

const MIB: usize = 1 << 20;

fn scratch() -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "lampas-spool-budget-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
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

fn push_spill(spool: &mut ChunkSpool, seed: u64) -> Result<(), Error> {
    spool.push(
        ids::COMMAND,
        Category::Command,
        &incompressible(4 * MIB, seed),
    )
}

#[test]
fn spool_budget_rejects_a_spill_before_writing_a_file() {
    let directory = scratch();
    let target = SpoolTarget::beside_limited(&directory.join("capture.lcap"), Some(1024));
    let mut spool = ChunkSpool::new(&target);
    assert!(matches!(
        push_spill(&mut spool, 0x51),
        Err(Error::CaptureBudget { limit: 1024 })
    ));
    assert!(spool.is_faulted());
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    drop(spool);
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn spools_on_one_target_share_the_budget() {
    let directory = scratch();
    let target = SpoolTarget::beside_limited(&directory.join("capture.lcap"), Some(5 * MIB as u64));
    let mut first = ChunkSpool::new(&target);
    push_spill(&mut first, 0x52).unwrap();
    let mut second = ChunkSpool::new(&target);
    assert!(matches!(
        push_spill(&mut second, 0x53),
        Err(Error::CaptureBudget { .. })
    ));
    drop(second);
    drop(first);
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn dropping_a_spool_releases_its_budget() {
    let directory = scratch();
    let target = SpoolTarget::beside_limited(&directory.join("capture.lcap"), Some(5 * MIB as u64));
    let mut first = ChunkSpool::new(&target);
    push_spill(&mut first, 0x54).unwrap();
    drop(first);
    let mut second = ChunkSpool::new(&target);
    push_spill(&mut second, 0x55).unwrap();
    drop(second);
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn merging_moves_the_budget_charge_with_the_parts() {
    let directory = scratch();
    let target = SpoolTarget::beside_limited(&directory.join("capture.lcap"), Some(5 * MIB as u64));
    let mut source = ChunkSpool::new(&target);
    push_spill(&mut source, 0x56).unwrap();
    let mut destination = ChunkSpool::new(&target);
    destination.merge(source).unwrap();
    assert!(matches!(
        push_spill(&mut destination, 0x57),
        Err(Error::CaptureBudget { .. })
    ));
    drop(destination);
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    std::fs::remove_dir_all(directory).unwrap();
}
