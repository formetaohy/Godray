use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_format::chunk::ids;
use lampas_format::policy::{Category, compress};
use lampas_format::reader::{RawHeader, decode_payload};
use lampas_format::spool::{ChunkSpool, DedupBlock};
use lampas_format::stream::FLAG_COMPRESSED;
use lampas_format::{Record, SpoolTarget};
use xxhash_rust::xxh3::Xxh3;

fn scratch(name: &str) -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "lampas-spool-dedup-{name}-{}-{}",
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
fn streaming_dedup_blocks_match_payload_pushes() {
    let directory = scratch("equivalent");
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

#[test]
fn content_dedup_skips_repeated_blocks_across_resources() {
    let directory = scratch("content");
    let target = SpoolTarget::beside(&directory.join("capture.lcap"));
    let mut spool = ChunkSpool::new(&target);
    let data: Vec<u8> = (0..(64 << 10) + 13)
        .map(|value| (value * 7) as u8)
        .collect();
    let first =
        lampas_format::content::push_dedup_content(&mut spool, Category::Texture, &data).unwrap();
    let second =
        lampas_format::content::push_dedup_content(&mut spool, Category::Texture, &data).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.len(), 2);
    assert_eq!(spool.chunk_count(), 2);
    assert_eq!(spool.dedup_index().len(), 2);
    let stats = spool.stats();
    assert_eq!(stats.dedup_blocks, 2);
    assert_eq!(stats.dedup_references, 4);
    assert_eq!(stats.dedup_reused_blocks, 2);
    assert_eq!(stats.dedup_reused_bytes, data.len() as u64);
    assert_eq!(
        stats.dedup_saved_bytes(data.len() as u64 * 2),
        data.len() as u64
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn dedup_index_merge_batch_and_compressed_payload_behaviour() {
    let directory = scratch("index");
    let target = SpoolTarget::beside(&directory.join("capture.lcap"));
    let mut single = ChunkSpool::new(&target);
    let block = DedupBlock::new(b"shared-block");
    let mut payload = block.key().to_vec();
    payload.extend_from_slice(b"shared-block");
    single
        .push(ids::DEDUP_BLOCK, Category::Texture, &payload)
        .unwrap();
    let index = single.dedup_index();
    assert_eq!(index.len(), 1);
    assert_eq!(index[0], (block.key(), 0));

    let mut left = ChunkSpool::new(&target);
    let alpha = DedupBlock::new(b"alpha");
    let beta = DedupBlock::new(b"beta");
    for _ in 0..2 {
        left.push_dedup_block(Category::Texture, alpha).unwrap();
    }
    let left_len = left.len();
    let mut right = ChunkSpool::new(&target);
    right.push_dedup_block(Category::Texture, beta).unwrap();
    right.push_dedup_block(Category::Texture, alpha).unwrap();
    let right_len = right.len();
    left.merge(right).unwrap();
    let index = left.dedup_index();
    assert_eq!(index.len(), 2);
    assert!(index.contains(&(alpha.key(), 0)));
    assert!(index.contains(&(beta.key(), left_len)));
    assert_eq!(left.len(), left_len + right_len);

    let mut batch_spool = ChunkSpool::new(&target);
    let records = vec![
        vec![Record::new(
            ids::WARNING,
            Category::Metadata,
            b"alpha".to_vec(),
        )],
        vec![Record::new(
            ids::CAPTURE_INFO,
            Category::Metadata,
            b"beta".to_vec(),
        )],
    ];
    batch_spool.push_batch(&records).unwrap();
    assert_eq!(batch_spool.chunk_count(), 2);
    assert_eq!(batch_spool.stats().metadata_chunks, 2);
    assert!(!batch_spool.is_empty());

    let data = vec![0u8; 64 << 10];
    let key = xxhash_rust::xxh3::xxh3_128(&data).to_le_bytes();
    let compressed = compress(Category::Geometry, &data)
        .unwrap()
        .expect("zeros must compress");
    let mut stored = key.to_vec();
    stored.extend_from_slice(&compressed);
    let mut payload = key.to_vec();
    payload.extend_from_slice(&data);
    let header = RawHeader {
        id: ids::DEDUP_BLOCK,
        flags: FLAG_COMPRESSED,
        category: Category::Geometry,
        part: 0,
        last: false,
        stored_len: stored.len() as u32,
        raw_len: payload.len() as u32,
        checksum: xxhash_rust::xxh3::xxh3_64(&payload),
    };
    let decoded = decode_payload(&header, stored).unwrap();
    assert_eq!(&decoded[..16], &key);
    assert_eq!(&decoded[16..], data);
    std::fs::remove_dir_all(directory).unwrap();
}
