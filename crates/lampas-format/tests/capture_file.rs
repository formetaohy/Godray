use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::GraphicsApi;
use lampas_format::chunk::ids;
use lampas_format::header::DigestScheme;
use lampas_format::policy::Category;
use lampas_format::reader::Verification;
use lampas_format::section::SectionKind;
use lampas_format::spool::{ChunkSpool, SpoolTarget};
use lampas_format::{
    CHUNK_HEADER_LEN, CaptureReader, END_PAYLOAD_LEN, Error, Header, OwnedSection, RawFile,
    RecordCursor, Section, write, write_owned, write_owned_limited,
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
            "lampas-format-test-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("capture.lcap");
        Self { dir, path }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Fixture {
    path: PathBuf,
    objects: ChunkSpool,
    contents: ChunkSpool,
}

fn dedup_payload(data: &[u8]) -> Vec<u8> {
    let mut payload = xxhash_rust::xxh3::xxh3_128(data).to_le_bytes().to_vec();
    payload.extend_from_slice(data);
    payload
}

fn build_fixture(scratch: &Scratch) -> Fixture {
    let target = SpoolTarget::beside(&scratch.path);
    let mut objects = ChunkSpool::new(&target);
    objects
        .push(ids::WARNING, Category::Metadata, b"first-warning")
        .unwrap();
    objects
        .push(ids::WARNING, Category::Metadata, b"second-warning")
        .unwrap();
    let mut contents = ChunkSpool::new(&target);
    contents
        .push(
            ids::DEDUP_BLOCK,
            Category::Texture,
            &dedup_payload(b"shared-block"),
        )
        .unwrap();
    Fixture {
        path: scratch.path.clone(),
        objects,
        contents,
    }
}

fn write_fixture(fixture: &Fixture) -> u64 {
    let written = write(
        &fixture.path,
        GraphicsApi::Vulkan,
        &[
            Section {
                kind: SectionKind::Objects,
                spool: &fixture.objects,
            },
            Section {
                kind: SectionKind::Contents,
                spool: &fixture.contents,
            },
        ],
    )
    .unwrap();
    written.stats.chunks as u64
}

fn collect_warnings_result(path: &Path) -> Result<(), Error> {
    let mut reader = CaptureReader::open(path, Verification::Complete)?;
    while reader.next_metadata_chunk()?.is_some() {}
    Ok(())
}

fn mutate_chunk_lengths(
    pristine: &[u8],
    offset: u64,
    stored_len: Option<u32>,
    raw_len: Option<u32>,
    path: &Path,
) {
    let mut bytes = pristine.to_vec();
    let at = offset as usize;
    if let Some(stored) = stored_len {
        bytes[at + 8..at + 12].copy_from_slice(&stored.to_le_bytes());
    }
    if let Some(raw) = raw_len {
        bytes[at + 12..at + 16].copy_from_slice(&raw.to_le_bytes());
    }
    std::fs::write(path, &bytes).unwrap();
}

fn mutate_directory_chunks(pristine: &[u8], declared: u64, path: &Path) {
    let mut bytes = pristine.to_vec();
    let directory_offset =
        u64::from_le_bytes(bytes[12..20].try_into().expect("header offset")) as usize;
    let directory_len =
        u32::from_le_bytes(bytes[20..24].try_into().expect("header length")) as usize;
    let payload_start = directory_offset + 24;
    let chunks_at = payload_start + 4 + 4 + 8 + 8;
    bytes[chunks_at..chunks_at + 8].copy_from_slice(&declared.to_le_bytes());
    let checksum = xxhash_rust::xxh3::xxh3_64(&bytes[payload_start..payload_start + directory_len]);
    bytes[directory_offset + 16..directory_offset + 24].copy_from_slice(&checksum.to_le_bytes());
    std::fs::write(path, &bytes).unwrap();
}

#[test]
fn dedup_block_references_report_reuse_and_saved_bytes() {
    let scratch = Scratch::new("dedup-refs");
    let fixture = build_fixture(&scratch);
    write_fixture(&fixture);

    let mut reader = CaptureReader::open(&fixture.path, Verification::Complete).unwrap();
    while reader.next_metadata_chunk().unwrap().is_some() {}
    let key = xxhash_rust::xxh3::xxh3_128(b"shared-block").to_le_bytes();
    assert_eq!(reader.read_block(&key).unwrap().as_slice(), b"shared-block");
    assert_eq!(reader.read_block(&key).unwrap().as_slice(), b"shared-block");
    assert_eq!(reader.read_block(&key).unwrap().as_slice(), b"shared-block");
    let stats = reader.stats();
    assert_eq!(stats.stream.dedup_references, 3);
    assert_eq!(stats.stream.dedup_reused_blocks, 2);
    assert_eq!(stats.stream.dedup_reused_bytes, 24);
    assert_eq!(stats.stream.dedup_saved_bytes(100), 24);
    assert_eq!(
        stats.stream.dedup_summary(100),
        "blocks=1 references=3 reusedBlocks=2 rawBytes=12 storedBytes=12 savedBytes=24"
    );
}

#[test]
fn write_and_read_round_trip_preserves_chunks_stats_and_owned_output() {
    let scratch = Scratch::new("roundtrip");
    let fixture = build_fixture(&scratch);
    assert_eq!(write_fixture(&fixture), 5);

    let mut reader = CaptureReader::open(&fixture.path, Verification::Complete).unwrap();
    assert_eq!(reader.api(), GraphicsApi::Vulkan);
    let mut payloads = Vec::new();
    while let Some(chunk) = reader.next_metadata_chunk().unwrap() {
        assert_eq!(chunk.id, ids::WARNING);
        payloads.push(chunk.data);
    }
    assert_eq!(
        payloads,
        [b"first-warning".to_vec(), b"second-warning".to_vec()]
    );
    let stats = reader.stats();
    assert_eq!(stats.api, GraphicsApi::Vulkan);
    assert_eq!(stats.chunks, 6);
    assert_eq!(stats.category(Category::Metadata), 3);
    assert_eq!(stats.category(Category::Texture), 1);
    assert_eq!(stats.stream.dedup_blocks, 1);
    assert_eq!(stats.stream.dedup_raw_bytes, 12);
    assert_eq!(stats.stream.dedup_stored_bytes, 12);
    let section = reader.directory().find(SectionKind::Objects).unwrap();
    drop(reader);

    let mut cursor = RecordCursor::open(&fixture.path, section.offset, section.end()).unwrap();
    assert!(!cursor.exhausted());
    assert_eq!(
        cursor.next_record().unwrap().unwrap().data,
        b"first-warning"
    );
    assert_eq!(
        cursor.next_record().unwrap().unwrap().data,
        b"second-warning"
    );
    assert!(cursor.exhausted());
    assert!(cursor.next_record().unwrap().is_none());

    let owned_scratch = Scratch::new("owned");
    let owned = build_fixture(&owned_scratch);
    let written = write_owned(
        &owned_scratch.path,
        GraphicsApi::Vulkan,
        vec![
            OwnedSection {
                kind: SectionKind::Objects,
                spool: owned.objects,
            },
            OwnedSection {
                kind: SectionKind::Contents,
                spool: owned.contents,
            },
        ],
    )
    .unwrap();
    assert_eq!(written.stats.chunks, 5);
    assert_eq!(
        std::fs::read(&owned_scratch.path).unwrap(),
        std::fs::read(&fixture.path).unwrap()
    );
    let prefix = format!(
        "{}.spool.",
        owned_scratch.path.file_name().unwrap().to_string_lossy()
    );
    let leftovers = std::fs::read_dir(&owned_scratch.dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn write_rejects_existing_destination_empty_sections_and_budget_without_publishing() {
    let scratch = Scratch::new("write-errors");
    let fixture = build_fixture(&scratch);
    write_fixture(&fixture);
    let again = write(
        &fixture.path,
        GraphicsApi::Vulkan,
        &[Section {
            kind: SectionKind::Objects,
            spool: &fixture.objects,
        }],
    );
    assert!(matches!(again, Err(Error::DestinationExists(_))));

    let empty_path = scratch.file("empty.lcap");
    let empty = write(&empty_path, GraphicsApi::Vulkan, &[]);
    assert!(matches!(empty, Err(Error::EmptyDirectory)));
    assert!(!empty_path.exists());

    let budget_scratch = Scratch::new("budget");
    let budget_fixture = build_fixture(&budget_scratch);
    let budget = write_owned_limited(
        &budget_scratch.path,
        GraphicsApi::Vulkan,
        vec![
            OwnedSection {
                kind: SectionKind::Objects,
                spool: budget_fixture.objects,
            },
            OwnedSection {
                kind: SectionKind::Contents,
                spool: budget_fixture.contents,
            },
        ],
        Some(32),
    );
    match budget {
        Err(Error::Io(error)) => assert_eq!(error.kind(), ErrorKind::FileTooLarge),
        _ => panic!("budget failure must surface as an io error"),
    }
    assert!(!budget_scratch.path.exists());
    assert_eq!(std::fs::read_dir(&budget_scratch.dir).unwrap().count(), 0);
}

#[test]
fn reader_rejects_corrupted_headers_payloads_digests_and_trailing_data() {
    let scratch = Scratch::new("corrupt");
    let fixture = build_fixture(&scratch);
    write_fixture(&fixture);
    let pristine = std::fs::read(&fixture.path).unwrap();

    let bad_magic = scratch.file("bad-magic.lcap");
    let mut bytes = pristine.clone();
    bytes[0] = b'X';
    std::fs::write(&bad_magic, &bytes).unwrap();
    assert!(matches!(
        CaptureReader::open(&bad_magic, Verification::Structural),
        Err(Error::Magic(_))
    ));

    let future_version = scratch.file("future-version.lcap");
    let mut bytes = pristine.clone();
    bytes[10..12].copy_from_slice(&9u16.to_le_bytes());
    std::fs::write(&future_version, &bytes).unwrap();
    assert!(matches!(
        CaptureReader::open(&future_version, Verification::Structural),
        Err(Error::UnsupportedVersion { found: 9, .. })
    ));

    let unknown_flags = scratch.file("unknown-flags.lcap");
    let mut bytes = pristine.clone();
    bytes[24] = 1;
    std::fs::write(&unknown_flags, &bytes).unwrap();
    assert!(matches!(
        CaptureReader::open(&unknown_flags, Verification::Structural),
        Err(Error::HeaderFlags(1))
    ));

    let truncated = scratch.file("truncated.lcap");
    std::fs::write(&truncated, &pristine[..pristine.len() / 2]).unwrap();
    assert!(CaptureReader::open(&truncated, Verification::Complete).is_err());

    let corrupted = scratch.file("flipped.lcap");
    let mut bytes = pristine.clone();
    let needle = b"first-warning";
    let position = bytes
        .windows(needle.len())
        .position(|window| window == needle)
        .expect("fixture payload is stored verbatim");
    bytes[position] ^= 0xFF;
    std::fs::write(&corrupted, &bytes).unwrap();
    assert!(matches!(
        collect_warnings_result(&corrupted),
        Err(Error::Checksum { .. })
    ));

    let trailing = scratch.file("trailing.lcap");
    let mut bytes = pristine.clone();
    bytes.push(0);
    std::fs::write(&trailing, &bytes).unwrap();
    assert!(matches!(
        collect_warnings_result(&trailing),
        Err(Error::TrailingData)
    ));

    let digest_tampered = scratch.file("digest.lcap");
    let mut bytes = pristine;
    let end = bytes.len() - (CHUNK_HEADER_LEN + END_PAYLOAD_LEN as usize);
    let payload = end + CHUNK_HEADER_LEN;
    bytes[payload + 8] ^= 0xFF;
    let checksum = xxhash_rust::xxh3::xxh3_64(&bytes[payload..payload + 24]).to_le_bytes();
    bytes[end + 16..end + 24].copy_from_slice(&checksum);
    std::fs::write(&digest_tampered, &bytes).unwrap();
    assert!(matches!(
        collect_warnings_result(&digest_tampered),
        Err(Error::HashMismatch)
    ));
}

#[test]
fn cursors_and_raw_files_reject_skips_malformed_ranges_and_chunk_claims() {
    let scratch = Scratch::new("raw-claims");
    let fixture = build_fixture(&scratch);
    write_fixture(&fixture);
    let pristine = std::fs::read(&fixture.path).unwrap();

    let mut reader = CaptureReader::open(&fixture.path, Verification::Complete).unwrap();
    assert!(matches!(
        reader.skip_section(SectionKind::Contents),
        Err(Error::SkippedSectionVerification)
    ));
    drop(reader);
    let reader = CaptureReader::open(&fixture.path, Verification::Structural).unwrap();
    let objects = reader.directory().find(SectionKind::Objects).unwrap();
    let contents = reader.directory().find(SectionKind::Contents).unwrap();
    drop(reader);

    let directory_claim = scratch.file("directory-claim.lcap");
    let mut bytes = Header::new(
        lampas_format::FormatVersion::Current,
        GraphicsApi::Vulkan,
        DigestScheme::Whole,
        1u32 << 28,
    )
    .encode();
    bytes.extend_from_slice(&999u32.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&(1u32 << 28).to_le_bytes());
    bytes.extend_from_slice(&(1u32 << 28).to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    std::fs::write(&directory_claim, &bytes).unwrap();
    assert!(matches!(
        RawFile::open(&directory_claim),
        Err(Error::SectionCount(_))
    ));

    let mut raw = RawFile::open(&fixture.path).unwrap();
    assert!(matches!(
        raw.read_range(raw.file_len - 4, 1024),
        Err(Error::RangeBeyondFile { .. })
    ));
    assert!(matches!(
        raw.read_range(u64::MAX - 1, 1024),
        Err(Error::RangeBeyondFile { .. })
    ));

    let huge_stored = scratch.file("huge-stored.lcap");
    mutate_chunk_lengths(
        &pristine,
        contents.offset,
        Some(u32::MAX),
        None,
        &huge_stored,
    );
    let mut file = RawFile::open(&huge_stored).unwrap();
    let entry = file.directory.find(SectionKind::Contents).unwrap();
    assert!(matches!(file.scan(entry), Err(Error::ChunkTooLarge { .. })));

    let huge_raw = scratch.file("huge-raw.lcap");
    mutate_chunk_lengths(
        &pristine,
        contents.offset,
        None,
        Some((256 * 1024 * 1024) + 1),
        &huge_raw,
    );
    let mut file = RawFile::open(&huge_raw).unwrap();
    let entry = file.directory.find(SectionKind::Contents).unwrap();
    assert!(matches!(
        file.scan(entry),
        Err(Error::ChunkRawTooLarge { .. })
    ));

    let beyond_file = scratch.file("beyond-file.lcap");
    mutate_chunk_lengths(
        &pristine,
        contents.offset,
        Some(1 << 20),
        None,
        &beyond_file,
    );
    let mut file = RawFile::open(&beyond_file).unwrap();
    let entry = file.directory.find(SectionKind::Contents).unwrap();
    assert!(matches!(
        file.scan(entry),
        Err(Error::PayloadBeyondFile { .. })
    ));

    let mismatched = scratch.file("mismatched.lcap");
    mutate_directory_chunks(&pristine, 3, &mismatched);
    let mut file = RawFile::open(&mismatched).unwrap();
    let entry = file.directory.find(SectionKind::Objects).unwrap();
    assert!(matches!(
        file.scan(entry),
        Err(Error::SectionChunks {
            section: "objects",
            declared: 3,
            actual: 2
        })
    ));

    let huge_declared = scratch.file("huge-declared.lcap");
    mutate_directory_chunks(&pristine, u64::MAX, &huge_declared);
    let mut file = RawFile::open(&huge_declared).unwrap();
    let entry = file.directory.find(SectionKind::Objects).unwrap();
    assert!(matches!(
        file.scan(entry),
        Err(Error::SectionChunks {
            section: "objects",
            declared: u64::MAX,
            ..
        })
    ));

    let cursor_claim = scratch.file("cursor-claim.lcap");
    mutate_chunk_lengths(
        &pristine,
        objects.offset,
        Some(u32::MAX),
        None,
        &cursor_claim,
    );
    let mut cursor = RecordCursor::open(&cursor_claim, objects.offset, objects.end()).unwrap();
    assert!(matches!(
        cursor.next_record(),
        Err(Error::ChunkTooLarge { .. })
    ));
}

#[test]
fn append_record_rewrites_sections_and_preserves_complete_verification() {
    let scratch = Scratch::new("append");
    let fixture = build_fixture(&scratch);
    write_fixture(&fixture);
    let original = std::fs::read(&fixture.path).unwrap();
    lampas_format::append_record(
        &fixture.path,
        SectionKind::Objects,
        ids::WARNING,
        Category::Metadata,
        b"appended-warning",
    )
    .unwrap();
    let updated = std::fs::read(&fixture.path).unwrap();
    assert_ne!(original, updated);
    let mut reader = CaptureReader::open(&fixture.path, Verification::Complete).unwrap();
    while reader.next_metadata_chunk().unwrap().is_some() {}
    let mut file = RawFile::open(&fixture.path).unwrap();
    let entry = file.directory.find(SectionKind::Objects).unwrap();
    let chunks = file.scan(entry).unwrap();
    assert_eq!(chunks.len(), 3);
    let payloads: Vec<Vec<u8>> = chunks
        .iter()
        .map(|chunk| file.chunk_payload(chunk).unwrap())
        .collect();
    assert!(
        payloads
            .iter()
            .any(|payload| payload == b"appended-warning")
    );
    let contents = file.directory.find(SectionKind::Contents).unwrap();
    assert_eq!(file.scan(contents).unwrap().len(), 2);
}

#[test]
fn whole_digest_capture_remains_readable() {
    let scratch = Scratch::new("whole-digest");
    let fixture = build_fixture(&scratch);
    write_fixture(&fixture);
    let mut bytes = std::fs::read(&fixture.path).unwrap();
    assert_eq!(bytes[9], DigestScheme::Sections.code());
    let end = bytes.len() - (CHUNK_HEADER_LEN + END_PAYLOAD_LEN as usize);
    bytes[9] = DigestScheme::Whole.code();
    let digest = xxhash_rust::xxh3::xxh3_128(&bytes[..end]).to_le_bytes();
    let payload = end + CHUNK_HEADER_LEN;
    bytes[payload + 8..payload + 24].copy_from_slice(&digest);
    let checksum = xxhash_rust::xxh3::xxh3_64(&bytes[payload..payload + 24]).to_le_bytes();
    bytes[end + 16..end + 24].copy_from_slice(&checksum);
    std::fs::write(&fixture.path, &bytes).unwrap();
    let mut reader = CaptureReader::open(&fixture.path, Verification::Complete).unwrap();
    let mut count = 0;
    while reader.next_metadata_chunk().unwrap().is_some() {
        count += 1;
    }
    assert_eq!(count, 2);
}
