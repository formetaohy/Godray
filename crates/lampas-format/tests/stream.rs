use lampas_core::GraphicsApi;
use lampas_format::policy::Category;
use lampas_format::stream::StreamStats;
use lampas_format::{CaptureStats, Record, chunk_id};

#[test]
fn stream_stats_account_merge_saturate_and_report_capture_ratio() {
    let mut stats = StreamStats::default();
    stats.account(Category::Command, 100, 80, true);
    stats.account(Category::Geometry, 50, 50, false);
    stats.account(Category::Texture, 10, 8, false);
    stats.account(Category::Metadata, 4, 4, false);
    assert_eq!(stats.chunks, 4);
    assert_eq!(stats.raw_bytes, 164);
    assert_eq!(stats.stored_bytes, 142);
    assert_eq!(stats.compressed_chunks, 1);
    assert_eq!(stats.command_chunks, 1);
    assert_eq!(stats.geometry_chunks, 1);
    assert_eq!(stats.texture_chunks, 1);
    assert_eq!(stats.metadata_chunks, 1);

    let mut saturated = StreamStats {
        chunks: u32::MAX,
        raw_bytes: u64::MAX,
        stored_bytes: u64::MAX,
        compressed_chunks: u64::MAX,
        command_chunks: u64::MAX,
        geometry_chunks: 0,
        texture_chunks: 0,
        metadata_chunks: 0,
        dedup_blocks: u64::MAX,
        dedup_raw_bytes: u64::MAX,
        dedup_stored_bytes: u64::MAX,
        dedup_references: u64::MAX,
        dedup_reused_blocks: u64::MAX,
        dedup_reused_bytes: u64::MAX,
    };
    saturated.account(Category::Command, 1, 1, true);
    saturated.account_dedup(1, 1);
    saturated.account_dedup_reference(1, true);
    assert_eq!(saturated.chunks, u32::MAX);
    assert_eq!(saturated.raw_bytes, u64::MAX);
    assert_eq!(saturated.stored_bytes, u64::MAX);
    assert_eq!(saturated.compressed_chunks, u64::MAX);
    assert_eq!(saturated.command_chunks, u64::MAX);
    assert_eq!(saturated.dedup_blocks, u64::MAX);
    assert_eq!(saturated.dedup_raw_bytes, u64::MAX);
    assert_eq!(saturated.dedup_stored_bytes, u64::MAX);
    assert_eq!(saturated.dedup_references, u64::MAX);
    assert_eq!(saturated.dedup_reused_blocks, u64::MAX);
    assert_eq!(saturated.dedup_reused_bytes, u64::MAX);

    let mut left = StreamStats::default();
    left.account(Category::Texture, 30, 20, true);
    left.account_dedup(12, 8);
    left.account_dedup_reference(12, false);
    let mut right = StreamStats::default();
    right.account(Category::Texture, 10, 5, false);
    right.account(Category::Metadata, 2, 2, false);
    right.account_dedup(4, 2);
    right.account_dedup_reference(4, true);
    left.merge(&right);
    assert_eq!(left.chunks, 3);
    assert_eq!(left.raw_bytes, 42);
    assert_eq!(left.stored_bytes, 27);
    assert_eq!(left.compressed_chunks, 1);
    assert_eq!(left.texture_chunks, 2);
    assert_eq!(left.metadata_chunks, 1);
    assert_eq!(left.dedup_blocks, 2);
    assert_eq!(left.dedup_raw_bytes, 16);
    assert_eq!(left.dedup_stored_bytes, 10);
    assert_eq!(left.dedup_references, 2);
    assert_eq!(left.dedup_reused_blocks, 1);
    assert_eq!(left.dedup_reused_bytes, 4);
    assert_eq!(left.dedup_saved_bytes(1_000), 4);
    assert_eq!(
        left.dedup_summary(1_000),
        "blocks=2 references=2 reusedBlocks=1 rawBytes=16 storedBytes=10 savedBytes=4"
    );

    let capture = CaptureStats {
        api: GraphicsApi::Vulkan,
        version: lampas_format::FormatVersion::Current,
        chunks: 9,
        stream: left,
    };
    assert_eq!(capture.category(Category::Texture), 2);
    assert_eq!(capture.category(Category::Metadata), 1);
    assert_eq!(capture.ratio(), 27.0 / 42.0);
    let empty = CaptureStats {
        api: GraphicsApi::Metal,
        version: lampas_format::FormatVersion::Legacy,
        chunks: 0,
        stream: StreamStats::default(),
    };
    assert_eq!(empty.ratio(), 1.0);

    let record = Record::new(chunk_id(b"WARN"), Category::Metadata, vec![1, 2, 3]);
    assert_eq!(record.id, chunk_id(b"WARN"));
    assert_eq!(record.category, Category::Metadata);
    assert_eq!(record.payload, vec![1, 2, 3]);
}
