use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_format::{ChunkSpool, SpoolTarget};
use lampas_minimize::splice::{BlockWriter, ordinal_remap, splice_block};
use lampas_model::{COMMAND_BLOCK_TARGET_BYTES, CommandBlockEncoder};

fn unique_path(name: &str) -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "lampas-minimize-splice-{name}-{}-{sequence}.lcap",
        std::process::id()
    ))
}

fn block(recording: u32, bodies: &[&[u8]]) -> Vec<u8> {
    let mut encoder = CommandBlockEncoder::new(recording);
    for body in bodies {
        encoder.emit(|writer| writer.bytes(body));
    }
    encoder.finish()
}

#[test]
fn ordinal_remap_accounts_for_deleted_known_actions_and_keeps_unknown_ordinals() {
    let total = BTreeSet::from([1, 3, 5]);
    let kept = BTreeSet::from([1, 5]);
    let cases = [
        (1, Some(1)),
        (5, Some(4)),
        (3, None),
        (2, Some(2)),
        (4, Some(3)),
        (7, Some(6)),
        (0, Some(0)),
    ];
    for (ordinal, expected) in cases {
        assert_eq!(
            ordinal_remap(&total, &kept, ordinal),
            expected,
            "ordinal {ordinal}"
        );
    }
    assert_eq!(ordinal_remap(&total, &total, 5), Some(5));
    assert_eq!(
        ordinal_remap(&BTreeSet::new(), &BTreeSet::new(), 9),
        Some(9)
    );
}

#[test]
fn splice_block_keeps_commands_and_respects_base_ordinal() {
    let path = unique_path("splice-keep");
    let target = SpoolTarget::beside(&path);
    let mut spool = ChunkSpool::new(&target);
    let payload = block(7, &[b"alpha", b"bravo", b"charlie"]);
    let mut writer = BlockWriter::new(7);
    let scanned = splice_block(
        &payload,
        &mut spool,
        7,
        0,
        &BTreeSet::from([1]),
        &mut writer,
    )
    .unwrap();
    assert_eq!(scanned, 3);
    assert_eq!(writer.commands, 2);
    writer.seal(&mut spool).unwrap();
    assert_eq!(spool.chunk_count(), 1);
    let path = unique_path("splice-base");
    let target = SpoolTarget::beside(&path);
    let mut spool = ChunkSpool::new(&target);
    let payload = block(3, &[b"one", b"two"]);
    let mut writer = BlockWriter::new(3);
    let scanned = splice_block(
        &payload,
        &mut spool,
        3,
        10,
        &BTreeSet::from([10]),
        &mut writer,
    )
    .unwrap();
    assert_eq!(scanned, 2);
    assert_eq!(writer.commands, 1);
}

#[test]
fn splice_block_rejects_mismatched_recording_and_truncated_payload() {
    let path = unique_path("splice-invalid");
    let target = SpoolTarget::beside(&path);
    let mut spool = ChunkSpool::new(&target);
    let payload = block(9, &[b"one"]);
    let mut writer = BlockWriter::new(7);
    let result = splice_block(&payload, &mut spool, 7, 0, &BTreeSet::new(), &mut writer);
    assert!(result.is_err());
    assert_eq!(writer.commands, 0);
    let mut payload = block(7, &[b"alpha", b"bravo"]);
    payload.truncate(10);
    let mut writer = BlockWriter::new(7);
    let result = splice_block(&payload, &mut spool, 7, 0, &BTreeSet::new(), &mut writer);
    assert!(result.is_err());
    assert_eq!(writer.commands, 0);
}

#[test]
fn block_writer_seals_on_demand_and_when_the_target_size_is_reached() {
    let path = unique_path("block-writer");
    let target = SpoolTarget::beside(&path);
    let mut spool = ChunkSpool::new(&target);
    let mut writer = BlockWriter::new(1);
    writer.seal(&mut spool).unwrap();
    assert_eq!(writer.commands, 0);
    assert_eq!(spool.chunk_count(), 0);
    assert!(spool.is_empty());
    writer.emit(&mut spool, b"body").unwrap();
    assert_eq!(writer.commands, 1);
    writer.seal(&mut spool).unwrap();
    assert_eq!(spool.chunk_count(), 1);
    writer.seal(&mut spool).unwrap();
    assert_eq!(spool.chunk_count(), 1);
    let mut automatic = BlockWriter::new(2);
    let large = vec![0u8; COMMAND_BLOCK_TARGET_BYTES + 1];
    automatic.emit(&mut spool, &large).unwrap();
    assert_eq!(spool.chunk_count(), 1);
    automatic.emit(&mut spool, b"tail").unwrap();
    assert_eq!(spool.chunk_count(), 2);
    assert_eq!(automatic.commands, 2);
    automatic.seal(&mut spool).unwrap();
    assert_eq!(spool.chunk_count(), 3);
}
