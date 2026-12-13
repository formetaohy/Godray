use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::GraphicsApi;
use lampas_core::binary::Writer as PayloadWriter;
use xxhash_rust::xxh3::Xxh3;

use crate::chunk::{END_PAYLOAD_LEN, ids};
use crate::error::Error;
use crate::policy::Category;
use crate::section::{SectionDirectory, SectionEntry, SectionKind};
use crate::spool::ChunkSpool;
use crate::stream::{CATEGORY_SHIFT, CHUNK_HEADER_LEN, StreamStats};

pub const MAGIC: [u8; 8] = *b"LAMPACAP";
pub const FORMAT_VERSION: u8 = 43;
pub const HEADER_LEN: usize = 28;
pub const CAPTURE_MAX_BYTES_ENV: &str = "LAMPAS_CAPTURE_MAX_BYTES";
const FAULT_WRITE_BYTES_ENV: &str = "LAMPAS_FAULT_WRITE_BYTES";

pub struct Section<'a> {
    pub kind: SectionKind,
    pub spool: &'a ChunkSpool,
}

pub struct OwnedSection {
    pub kind: SectionKind,
    pub spool: ChunkSpool,
}

enum SectionRef<'a> {
    Borrowed(SectionKind, &'a ChunkSpool),
    Owned(Box<OwnedSection>),
}

impl SectionRef<'_> {
    fn kind(&self) -> SectionKind {
        match self {
            Self::Borrowed(kind, _) => *kind,
            Self::Owned(section) => section.kind,
        }
    }

    fn spool(&self) -> &ChunkSpool {
        match self {
            Self::Borrowed(_, spool) => spool,
            Self::Owned(section) => &section.spool,
        }
    }

    fn write_to<W: Write>(self, sink: &mut W, hasher: &mut Xxh3) -> Result<(), Error> {
        match self {
            Self::Borrowed(_, spool) => spool.write_to(sink, hasher),
            Self::Owned(section) => section.spool.write_to_releasing(sink, hasher),
        }
    }
}

fn borrowed_sections<'a>(sections: &[Section<'a>]) -> Vec<SectionRef<'a>> {
    sections
        .iter()
        .map(|section| SectionRef::Borrowed(section.kind, section.spool))
        .collect()
}

pub struct Written {
    pub path: PathBuf,
    pub stats: StreamStats,
}

struct Limits {
    fault_bytes: Option<u64>,
    budget_bytes: Option<u64>,
}

impl Limits {
    fn from_environment() -> Result<Self, Error> {
        Ok(Self {
            fault_bytes: limit_from_environment(FAULT_WRITE_BYTES_ENV)?,
            budget_bytes: limit_from_environment(CAPTURE_MAX_BYTES_ENV)?,
        })
    }
}

fn limit_from_environment(name: &'static str) -> Result<Option<u64>, Error> {
    parse_limit(name, std::env::var_os(name))
}

fn parse_limit(name: &'static str, value: Option<OsString>) -> Result<Option<u64>, Error> {
    let Some(value) = value else {
        return Ok(None);
    };
    let text = value.to_str().ok_or_else(|| Error::InvalidLimit {
        name,
        value: value.to_string_lossy().into_owned(),
    })?;
    text.parse().map(Some).map_err(|_| Error::InvalidLimit {
        name,
        value: text.to_owned(),
    })
}

struct Sink {
    file: BufWriter<File>,
    fault_bytes: Option<u64>,
    budget_bytes: Option<u64>,
    written: u64,
}

impl Sink {
    fn new(file: File, limits: Limits) -> Self {
        Self {
            file: BufWriter::new(file),
            fault_bytes: limits.fault_bytes,
            budget_bytes: limits.budget_bytes,
            written: 0,
        }
    }

    fn get_ref(&self) -> &File {
        self.file.get_ref()
    }
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let projected = self.written.saturating_add(bytes.len() as u64);
        if let Some(budget) = self.budget_bytes
            && projected > budget
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::FileTooLarge,
                format!("capture output exceeds the {budget} byte limit"),
            ));
        }
        let written = match self.fault_bytes.as_mut() {
            Some(limit) => {
                if *limit == 0 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::StorageFull,
                        "injected capture disk full",
                    ));
                }
                let take = bytes
                    .len()
                    .min(usize::try_from(*limit).unwrap_or(usize::MAX));
                let written = self.file.write(&bytes[..take])?;
                *limit = limit.saturating_sub(written as u64);
                written
            }
            None => self.file.write(bytes)?,
        };
        self.written = self.written.saturating_add(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

pub fn write(
    destination: &Path,
    api: GraphicsApi,
    sections: &[Section<'_>],
) -> Result<Written, Error> {
    write_with_limits(destination, api, sections, Limits::from_environment()?)
}

pub fn write_owned(
    destination: &Path,
    api: GraphicsApi,
    sections: Vec<OwnedSection>,
) -> Result<Written, Error> {
    write_owned_limited(destination, api, sections, None)
}

pub fn write_owned_limited(
    destination: &Path,
    api: GraphicsApi,
    sections: Vec<OwnedSection>,
    budget_bytes: Option<u64>,
) -> Result<Written, Error> {
    let mut limits = Limits::from_environment()?;
    if let Some(budget) = budget_bytes {
        limits.budget_bytes = Some(budget);
    }
    write_refs(
        destination,
        api,
        sections
            .into_iter()
            .map(|section| SectionRef::Owned(Box::new(section)))
            .collect(),
        limits,
    )
}

fn write_with_limits(
    destination: &Path,
    api: GraphicsApi,
    sections: &[Section<'_>],
    limits: Limits,
) -> Result<Written, Error> {
    write_refs(destination, api, borrowed_sections(sections), limits)
}

fn write_refs(
    destination: &Path,
    api: GraphicsApi,
    sections: Vec<SectionRef<'_>>,
    limits: Limits,
) -> Result<Written, Error> {
    if destination.exists() {
        return Err(Error::DestinationExists(destination.to_owned()));
    }
    let temporary = temporary_path(destination);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let mut guard = TemporaryFile {
        file: Sink::new(file, limits),
        path: temporary,
        committed: false,
    };
    let stats = encode_refs(&mut guard.file, api, sections)?;
    guard.file.flush()?;
    guard.file.get_ref().sync_all()?;
    publish(&guard.path, destination)?;
    guard.committed = true;
    Ok(Written {
        path: destination.to_owned(),
        stats,
    })
}

fn publish(temporary: &Path, destination: &Path) -> Result<(), Error> {
    match std::fs::hard_link(temporary, destination) {
        Ok(()) => {
            std::fs::remove_file(temporary)?;
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(Error::DestinationExists(destination.to_owned()))
        }
        Err(_) => copy_publish(temporary, destination),
    }
}

fn copy_publish(temporary: &Path, destination: &Path) -> Result<(), Error> {
    let mut source = File::open(temporary)?;
    let target = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
    {
        Ok(target) => target,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(Error::DestinationExists(destination.to_owned()));
        }
        Err(error) => return Err(Error::Io(error)),
    };
    let mut guard = PublishedFile {
        file: target,
        path: destination.to_owned(),
        committed: false,
    };
    std::io::copy(&mut source, &mut guard.file)?;
    guard.file.flush()?;
    guard.file.sync_all()?;
    guard.committed = true;
    std::fs::remove_file(temporary)?;
    Ok(())
}

struct PublishedFile {
    file: File,
    path: PathBuf,
    committed: bool,
}

impl Drop for PublishedFile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub const DEDUP_ENTRY_LEN: usize = 24;

fn dedup_index_len(entries: usize) -> u64 {
    (CHUNK_HEADER_LEN + 4 + entries * DEDUP_ENTRY_LEN) as u64
}

fn dedup_index_payload(entries: &[([u8; 16], u64)]) -> Vec<u8> {
    let mut writer = PayloadWriter::new();
    writer.u32(u32::try_from(entries.len()).expect("lampas dedup index fits the capture format"));
    for (key, offset) in entries {
        writer.bytes(key);
        writer.u64(*offset);
    }
    writer.finish()
}

fn encode_refs<W: Write>(
    file: &mut W,
    api: GraphicsApi,
    sections: Vec<SectionRef<'_>>,
) -> Result<StreamStats, Error> {
    if sections.is_empty() {
        return Err(Error::EmptyDirectory);
    }
    let mut dedup_entries: Vec<Vec<([u8; 16], u64)>> = Vec::with_capacity(sections.len());
    for section in &sections {
        dedup_entries.push(match section.kind() == SectionKind::Contents {
            true => section.spool().dedup_index(),
            false => Vec::new(),
        });
    }
    let directory_len = SectionDirectory::encoded_len(sections.len());
    let mut cursor = HEADER_LEN as u64 + (CHUNK_HEADER_LEN + directory_len) as u64;
    let mut entries = Vec::with_capacity(sections.len());
    for (section, dedup) in sections.iter().zip(&dedup_entries) {
        let length = section.spool().len()
            + if dedup.is_empty() {
                0
            } else {
                dedup_index_len(dedup.len())
            };
        let chunks = u64::from(section.spool().chunk_count()) + u64::from(!dedup.is_empty());
        entries.push(SectionEntry {
            kind: section.kind(),
            offset: cursor,
            length,
            chunks,
        });
        cursor = cursor.saturating_add(length);
    }
    let directory = SectionDirectory::new(entries)?;
    directory.require_layout(HEADER_LEN as u64 + (CHUNK_HEADER_LEN + directory_len) as u64)?;

    let mut hasher = Xxh3::new();
    let mut header = Vec::with_capacity(HEADER_LEN);
    header.extend_from_slice(&MAGIC);
    header.push(api.code());
    header.push(FORMAT_VERSION);
    header.extend_from_slice(&[0, 0]);
    header.extend_from_slice(&(HEADER_LEN as u64).to_le_bytes());
    header.extend_from_slice(&(directory_len as u32).to_le_bytes());
    header.extend_from_slice(&0u32.to_le_bytes());
    write_hashed(file, &mut hasher, &header)?;

    let mut payload = PayloadWriter::new();
    directory.encode(&mut payload)?;
    let payload = payload.finish();
    debug_assert_eq!(payload.len(), directory_len);
    write_hashed(
        file,
        &mut hasher,
        &chunk_record(ids::SECTION_DIRECTORY, &payload),
    )?;

    let mut chunks = 1u64;
    let mut stats = StreamStats {
        chunks: 1,
        raw_bytes: directory_len as u64,
        stored_bytes: (CHUNK_HEADER_LEN + directory_len) as u64,
        ..StreamStats::default()
    };
    for (section, dedup) in sections.into_iter().zip(dedup_entries) {
        let kind = section.kind();
        let chunk_count = section.spool().chunk_count();
        let section_stats = *section.spool().stats();
        section.write_to(file, &mut hasher)?;
        chunks = chunks.saturating_add(u64::from(chunk_count));
        stats.merge(&section_stats);
        if dedup.is_empty() {
            continue;
        }
        let section_entry = directory
            .entries()
            .iter()
            .find(|entry| entry.kind == kind)
            .expect("lampas directory carries every written section");
        let located: Vec<([u8; 16], u64)> = dedup
            .iter()
            .map(|(key, spool_offset)| (*key, section_entry.offset + spool_offset))
            .collect();
        let payload = dedup_index_payload(&located);
        let record = chunk_record(ids::DEDUP_INDEX, &payload);
        write_hashed(file, &mut hasher, &record)?;
        chunks = chunks.saturating_add(1);
        stats.account(
            Category::Metadata,
            payload.len() as u64,
            payload.len() as u64,
            false,
        );
    }

    let mut end = PayloadWriter::new();
    end.u64(chunks);
    end.bytes(&hasher.digest128().to_le_bytes());
    let end = end.finish();
    debug_assert_eq!(end.len(), END_PAYLOAD_LEN as usize);
    file.write_all(&chunk_record(ids::END, &end))?;
    Ok(stats)
}

fn write_hashed<W: Write>(file: &mut W, hasher: &mut Xxh3, bytes: &[u8]) -> Result<(), Error> {
    file.write_all(bytes)?;
    hasher.update(bytes);
    Ok(())
}

fn chunk_record(id: crate::chunk::ChunkId, payload: &[u8]) -> Vec<u8> {
    let stored_len = u32::try_from(payload.len()).expect("chunk payload fits a chunk");
    let mut record = Vec::with_capacity(CHUNK_HEADER_LEN + payload.len());
    record.extend_from_slice(&id.raw().to_le_bytes());
    record.push(Category::Metadata.code() << CATEGORY_SHIFT);
    record.extend_from_slice(&[0, 0, 0]);
    record.extend_from_slice(&stored_len.to_le_bytes());
    record.extend_from_slice(&stored_len.to_le_bytes());
    record.extend_from_slice(&xxhash_rust::xxh3::xxh3_64(payload).to_le_bytes());
    record.extend_from_slice(payload);
    record
}

fn temporary_path(destination: &Path) -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut temporary = OsString::from(destination.as_os_str());
    temporary.push(format!(".{}.{sequence}.part", std::process::id()));
    PathBuf::from(temporary)
}

struct TemporaryFile {
    file: Sink,
    path: PathBuf,
    committed: bool,
}

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::ids;
    use crate::policy::Category;
    use crate::spool::{ChunkSpool, SpoolTarget};
    use std::io::ErrorKind;

    struct FullWriter {
        remaining: usize,
    }

    impl Write for FullWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.remaining == 0 {
                return Err(std::io::Error::new(
                    ErrorKind::StorageFull,
                    "injected disk full",
                ));
            }
            let take = bytes.len().min(self.remaining);
            self.remaining -= take;
            Ok(take)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn encode_reports_storage_full_mid_stream() {
        let target = SpoolTarget::temporary();
        let mut spool = ChunkSpool::new(&target);
        spool
            .push(ids::COMMAND, Category::Command, b"payload")
            .unwrap();
        let sections = [Section {
            kind: SectionKind::Objects,
            spool: &spool,
        }];
        let mut sink = FullWriter {
            remaining: HEADER_LEN + 8,
        };
        match encode_refs(&mut sink, GraphicsApi::Vulkan, borrowed_sections(&sections)) {
            Err(Error::Io(error)) => assert_eq!(error.kind(), ErrorKind::StorageFull),
            _ => panic!("disk full must surface as an io error"),
        }
    }

    #[test]
    fn sink_limit_faults_with_storage_full() {
        let destination = std::env::temp_dir().join("lampas-writer-sink-limit");
        let path = temporary_path(&destination);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let mut sink = Sink::new(
            file,
            Limits {
                fault_bytes: Some(4),
                budget_bytes: None,
            },
        );
        let error = sink.write_all(b"12345").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::StorageFull);
        drop(sink);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn sink_budget_rejects_bytes_past_the_capture_limit() {
        let destination = std::env::temp_dir().join("lampas-writer-sink-budget");
        let path = temporary_path(&destination);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let mut sink = Sink::new(
            file,
            Limits {
                fault_bytes: None,
                budget_bytes: Some(4),
            },
        );
        sink.write_all(b"1234").unwrap();
        let error = sink.write_all(b"5").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::FileTooLarge);
        assert_eq!(sink.written, 4);
        drop(sink);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn budget_failure_never_publishes_the_capture() {
        let directory =
            std::env::temp_dir().join(format!("lampas-writer-budget-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let destination = directory.join("capture.lcap");
        let target = SpoolTarget::temporary();
        let mut spool = ChunkSpool::new(&target);
        spool
            .push(ids::COMMAND, Category::Command, b"payload")
            .unwrap();
        let sections = [Section {
            kind: SectionKind::Objects,
            spool: &spool,
        }];
        let result = write_with_limits(
            &destination,
            GraphicsApi::Vulkan,
            &sections,
            Limits {
                fault_bytes: None,
                budget_bytes: Some(4),
            },
        );
        match result {
            Err(Error::Io(error)) => assert_eq!(error.kind(), ErrorKind::FileTooLarge),
            _ => panic!("budget failure must surface as an io error"),
        }
        assert!(!destination.exists());
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn capture_limits_reject_text_that_is_not_a_byte_count() {
        assert!(matches!(
            parse_limit(CAPTURE_MAX_BYTES_ENV, Some(OsString::from("many"))),
            Err(Error::InvalidLimit {
                name: CAPTURE_MAX_BYTES_ENV,
                ..
            })
        ));
        assert_eq!(
            parse_limit(CAPTURE_MAX_BYTES_ENV, Some(OsString::from("4096"))).unwrap(),
            Some(4096)
        );
        assert_eq!(parse_limit(CAPTURE_MAX_BYTES_ENV, None).unwrap(), None);
    }

    #[test]
    fn uncommitted_temporary_file_is_removed() {
        let destination = std::env::temp_dir().join("lampas-writer-drop");
        let path = temporary_path(&destination);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        {
            let _guard = TemporaryFile {
                file: Sink::new(
                    file,
                    Limits {
                        fault_bytes: None,
                        budget_bytes: None,
                    },
                ),
                path: path.clone(),
                committed: false,
            };
        }
        assert!(!path.exists());
    }
}
