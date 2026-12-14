use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_format::chunk::ids;
use lampas_format::policy::Category;
use lampas_format::spool::ChunkSpool;
use lampas_format::{DedupBlock, SpoolTarget};
use xxhash_rust::xxh3::Xxh3;

fn scratch() -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "lampas-spool-dedup-{}-{}",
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

fn spill(spool: &ChunkSpool) -> Vec<u8> {
    let mut bytes = Vec::new();
    spool.write_to(&mut bytes, &mut Xxh3::new()).unwrap();
    bytes
}

#[test]
fn streaming_dedup_block_matches_payload_push() {
    let directory = scratch();
    let target = SpoolTarget::beside(&directory.join("capture.lcap"));
    for data in [
        incompressible(64 << 10, 0x51),
        vec![0u8; 64 << 10],
        Vec::new(),
        vec![1, 2, 3],
    ] {
        let block = DedupBlock::new(&data);
        let mut payload = block.key().to_vec();
        payload.extend_from_slice(&data);

        let mut legacy = ChunkSpool::new(&target);
        legacy
            .push(ids::DEDUP_BLOCK, Category::Geometry, &payload)
            .unwrap();
        let mut streaming = ChunkSpool::new(&target);
        streaming
            .push_dedup_block(Category::Geometry, block)
            .unwrap();

        assert_eq!(spill(&legacy), spill(&streaming));
        assert_eq!(legacy.dedup_index(), streaming.dedup_index());
        assert_eq!(legacy.stats(), streaming.stats());
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn streaming_dedup_blocks_accumulate_like_payload_pushes() {
    let directory = scratch();
    let target = SpoolTarget::beside(&directory.join("capture.lcap"));
    let first = incompressible(64 << 10, 0x91);
    let second = vec![0u8; 64 << 10];

    let mut legacy = ChunkSpool::new(&target);
    let mut streaming = ChunkSpool::new(&target);
    for data in [&first, &second] {
        let block = DedupBlock::new(data);
        let mut payload = block.key().to_vec();
        payload.extend_from_slice(data);
        legacy
            .push(ids::DEDUP_BLOCK, Category::Geometry, &payload)
            .unwrap();
        streaming
            .push_dedup_block(Category::Geometry, block)
            .unwrap();
    }

    assert_eq!(spill(&legacy), spill(&streaming));
    assert_eq!(legacy.dedup_index(), streaming.dedup_index());
    assert_eq!(legacy.stats(), streaming.stats());
    std::fs::remove_dir_all(directory).unwrap();
}
