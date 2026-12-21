use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::GraphicsApi;
use lampas_format::chunk::ids;
use lampas_format::policy::Category;
use lampas_format::spool::{ChunkSpool, DedupBlock, SpoolTarget};
use lampas_format::{
    BASE_HEADER_LEN, CHUNK_HEADER_LEN, CaptureReader, FormatVersion, HEADER_LEN, LiveWriter,
    RawFile, Section, SectionDirectory, SectionKind, Verification,
};

struct Scratch {
    dir: PathBuf,
    path: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lampas-live-test-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("capture.lcap");
        Self { dir, path }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn content_header(resource: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&resource.to_le_bytes());
    bytes.extend_from_slice(&7u32.to_le_bytes());
    bytes.push(0);
    bytes
}

fn empty_spool(path: &std::path::Path) -> ChunkSpool {
    ChunkSpool::new(&SpoolTarget::beside(path))
}

#[test]
fn live_writer_round_trips_complete_capture_with_contiguous_sections() {
    let scratch = Scratch::new("roundtrip");
    let writer = LiveWriter::new(
        &scratch.path,
        GraphicsApi::Vulkan,
        &[
            SectionKind::Contents,
            SectionKind::Objects,
            SectionKind::Recordings,
            SectionKind::Frames,
        ],
        Some(SectionKind::Contents),
        None,
    );
    let content = writer.content();
    content
        .push(ids::CONTENT_HEADER, Category::Metadata, &content_header(11))
        .unwrap();
    content
        .push(ids::CONTENT, Category::Texture, b"payload")
        .unwrap();
    let target = SpoolTarget::beside(&scratch.path);
    let mut objects = ChunkSpool::new(&target);
    objects
        .push(ids::WARNING, Category::Metadata, b"warning")
        .unwrap();
    let recordings = empty_spool(&scratch.path);
    let frames = empty_spool(&scratch.path);
    let written = writer
        .finish(&[
            Section {
                kind: SectionKind::Objects,
                spool: &objects,
            },
            Section {
                kind: SectionKind::Recordings,
                spool: &recordings,
            },
            Section {
                kind: SectionKind::Frames,
                spool: &frames,
            },
        ])
        .unwrap();
    assert_eq!(written.path, scratch.path);
    let mut reader = CaptureReader::open(&scratch.path, Verification::Complete).unwrap();
    let directory_len = SectionDirectory::encoded_len(4);
    assert_eq!(
        reader
            .directory()
            .find(SectionKind::Contents)
            .unwrap()
            .offset,
        HEADER_LEN as u64 + (CHUNK_HEADER_LEN + directory_len) as u64
    );
    let mut chunks = Vec::new();
    while let Some(chunk) = reader.next_metadata_chunk().unwrap() {
        chunks.push((chunk.id, chunk.data));
    }
    assert_eq!(chunks, vec![(ids::WARNING, b"warning".to_vec())]);
}

#[test]
fn live_writer_matches_dedup_runs_aborts_empty_content_and_interleaves_pairs() {
    let block_scratch = Scratch::new("dedup-block");
    let run_scratch = Scratch::new("dedup-run");
    let data = b"lampas-direct-dedup-run".repeat(4);
    let (head, tail) = data.split_at(37);
    let parts = [head, tail];
    let key = xxhash_rust::xxh3::xxh3_128(&data).to_le_bytes();
    for (path, use_run) in [(&block_scratch.path, false), (&run_scratch.path, true)] {
        let writer = LiveWriter::new(
            path,
            GraphicsApi::Vulkan,
            &[SectionKind::Contents],
            Some(SectionKind::Contents),
            None,
        );
        let content = writer.content();
        if use_run {
            content
                .push_dedup_run(Category::Texture, key, &parts)
                .unwrap();
        } else {
            content
                .push_dedup_block(Category::Texture, DedupBlock::new(&data))
                .unwrap();
        }
        writer.finish(&[]).unwrap();
    }
    assert_eq!(
        std::fs::read(&block_scratch.path).unwrap(),
        std::fs::read(&run_scratch.path).unwrap()
    );

    let empty_scratch = Scratch::new("empty");
    let writer = LiveWriter::new(
        &empty_scratch.path,
        GraphicsApi::Vulkan,
        &[SectionKind::Contents, SectionKind::Objects],
        Some(SectionKind::Contents),
        None,
    );
    let target = SpoolTarget::beside(&empty_scratch.path);
    let mut objects = ChunkSpool::new(&target);
    objects
        .push(ids::WARNING, Category::Metadata, b"warning")
        .unwrap();
    writer
        .finish(&[Section {
            kind: SectionKind::Objects,
            spool: &objects,
        }])
        .unwrap();
    let reader = CaptureReader::open(&empty_scratch.path, Verification::Complete).unwrap();
    assert_eq!(
        reader
            .directory()
            .find(SectionKind::Contents)
            .unwrap()
            .length,
        0
    );
    drop(reader);

    let pair_scratch = Scratch::new("interleaved");
    let writer = LiveWriter::new(
        &pair_scratch.path,
        GraphicsApi::Vulkan,
        &[SectionKind::Contents],
        Some(SectionKind::Contents),
        None,
    );
    let content = writer.content();
    content
        .push_dedup_block(Category::Texture, DedupBlock::new(b"alpha-block"))
        .unwrap();
    content
        .push_group(&[
            (ids::CONTENT_HEADER, Category::Texture, content_header(11)),
            (ids::CONTENT_SUMMARY, Category::Texture, vec![0; 8]),
            (ids::CONTENT, Category::Texture, b"manifest-alpha".to_vec()),
        ])
        .unwrap();
    content
        .push_dedup_block(Category::Texture, DedupBlock::new(b"beta-block"))
        .unwrap();
    content
        .push_group(&[
            (ids::CONTENT_HEADER, Category::Texture, content_header(12)),
            (ids::CONTENT_SUMMARY, Category::Texture, vec![0; 8]),
            (ids::CONTENT, Category::Texture, b"manifest-beta".to_vec()),
        ])
        .unwrap();
    writer.finish(&[]).unwrap();
    let mut reader = CaptureReader::open(&pair_scratch.path, Verification::Content).unwrap();
    let locations = reader.collect_content().unwrap();
    assert_eq!(locations.len(), 2);
    assert_eq!(locations[0].resource, 11);
    assert_eq!(locations[1].resource, 12);
    assert_eq!(locations[0].frame, 7);
    assert_eq!(locations[1].stage, 0);
    drop(reader);

    let abort_scratch = Scratch::new("abort");
    let writer = LiveWriter::new(
        &abort_scratch.path,
        GraphicsApi::Vulkan,
        &[SectionKind::Contents],
        Some(SectionKind::Contents),
        None,
    );
    writer
        .content()
        .push(ids::WARNING, Category::Metadata, b"temporary")
        .unwrap();
    assert_eq!(std::fs::read_dir(&abort_scratch.dir).unwrap().count(), 1);
    assert!(!abort_scratch.path.exists());
    writer.abort();
    assert_eq!(std::fs::read_dir(&abort_scratch.dir).unwrap().count(), 0);
    assert!(!abort_scratch.path.exists());
}

#[test]
fn format_versions_write_distinct_headers_and_read_across_the_compatibility_window() {
    for (version, len, code) in [
        (FormatVersion::Legacy, BASE_HEADER_LEN, 0u16),
        (FormatVersion::V1, HEADER_LEN, 1u16),
        (FormatVersion::V2, HEADER_LEN, 2u16),
    ] {
        let scratch = Scratch::new(match version {
            FormatVersion::Legacy => "legacy-version",
            FormatVersion::V1 => "v1-version",
            FormatVersion::V2 => "v2-version",
        });
        let writer = LiveWriter::new_with_version(
            &scratch.path,
            GraphicsApi::Vulkan,
            &[SectionKind::Objects],
            None,
            None,
            version,
        );
        let target = SpoolTarget::beside(&scratch.path);
        let mut objects = ChunkSpool::new(&target);
        objects
            .push(ids::WARNING, Category::Metadata, b"warning")
            .unwrap();
        writer
            .finish(&[Section {
                kind: SectionKind::Objects,
                spool: &objects,
            }])
            .unwrap();
        let bytes = std::fs::read(&scratch.path).unwrap();
        assert_eq!(&bytes[..8], b"LAMPACAP");
        assert!(bytes.len() >= len);
        assert_eq!(u16::from_le_bytes(bytes[10..12].try_into().unwrap()), code);
        assert_eq!(
            u64::from_le_bytes(bytes[12..20].try_into().unwrap()),
            len as u64
        );
        let mut reader = CaptureReader::open(&scratch.path, Verification::Complete).unwrap();
        assert_eq!(reader.header().version, version);
        assert_eq!(reader.stats().version, version);
        let mut chunks = Vec::new();
        while let Some(chunk) = reader.next_metadata_chunk().unwrap() {
            chunks.push((chunk.id, chunk.data));
        }
        assert_eq!(chunks, vec![(ids::WARNING, b"warning".to_vec())]);
        drop(reader);
        if version != FormatVersion::LATEST {
            lampas_format::append_record(
                &scratch.path,
                SectionKind::Objects,
                ids::WARNING,
                Category::Metadata,
                b"appended",
            )
            .unwrap();
            let raw = RawFile::open(&scratch.path).unwrap();
            assert_eq!(raw.version(), version);
            drop(raw);
            let mut reader = CaptureReader::open(&scratch.path, Verification::Complete).unwrap();
            assert_eq!(reader.header().version, version);
            while reader.next_metadata_chunk().unwrap().is_some() {}
            assert_eq!(
                u16::from_le_bytes(
                    std::fs::read(&scratch.path).unwrap()[10..12]
                        .try_into()
                        .unwrap()
                ),
                version.code()
            );
        }
    }
}
