use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::GraphicsApi;
use lampas_core::binary::Writer as PayloadWriter;

use crate::error::Error;
use crate::policy::Category;
use crate::section::SectionKind;
use crate::spool::ChunkSpool;
use crate::stream::{CATEGORY_SHIFT, CHUNK_HEADER_LEN, StreamStats};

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

pub struct Written {
    pub path: PathBuf,
    pub stats: StreamStats,
}

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) fault_bytes: Option<u64>,
    pub(crate) budget_bytes: Option<u64>,
}

impl Limits {
    pub(crate) fn from_environment() -> Result<Self, Error> {
        Ok(Self {
            fault_bytes: limit_from_environment(FAULT_WRITE_BYTES_ENV)?,
            budget_bytes: limit_from_environment(CAPTURE_MAX_BYTES_ENV)?,
        })
    }

    pub(crate) fn with_budget(budget: Option<u64>) -> Result<Self, Error> {
        let mut limits = Self::from_environment()?;
        if budget.is_some() {
            limits.budget_bytes = budget;
        }
        Ok(limits)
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

pub(crate) struct Sink {
    file: BufWriter<File>,
    fault_bytes: Option<u64>,
    budget_bytes: Option<u64>,
    written: u64,
}

impl Sink {
    pub(crate) fn new(file: File, limits: Limits) -> Self {
        Self {
            file: BufWriter::new(file),
            fault_bytes: limits.fault_bytes,
            budget_bytes: limits.budget_bytes,
            written: 0,
        }
    }

    pub(crate) fn seek(&mut self, position: u64) -> std::io::Result<u64> {
        self.file.seek(std::io::SeekFrom::Start(position))
    }

    pub(crate) fn sync_all(&mut self) -> std::io::Result<()> {
        self.file.flush()?;
        self.file.get_ref().sync_all()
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
    let limits = Limits::with_budget(budget_bytes)?;
    let borrowed: Vec<Section<'_>> = sections
        .iter()
        .map(|section| Section {
            kind: section.kind,
            spool: &section.spool,
        })
        .collect();
    write_with_limits(destination, api, &borrowed, limits)
}

fn write_with_limits(
    destination: &Path,
    api: GraphicsApi,
    sections: &[Section<'_>],
    limits: Limits,
) -> Result<Written, Error> {
    if sections.is_empty() {
        return Err(Error::EmptyDirectory);
    }
    let kinds: Vec<SectionKind> = sections.iter().map(|section| section.kind).collect();
    let writer = crate::live::LiveWriter::with_limits(
        destination,
        api,
        &kinds,
        None,
        Some(limits),
        limits.budget_bytes,
    );
    writer.finish(sections)
}

pub(crate) fn publish(temporary: &Path, destination: &Path) -> Result<(), Error> {
    match std::fs::hard_link(temporary, destination) {
        Ok(()) => {
            let _ = std::fs::remove_file(temporary);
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
    let _ = std::fs::remove_file(temporary);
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

pub(crate) fn dedup_index_payload(entries: &[([u8; 16], u64)]) -> Vec<u8> {
    let mut writer = PayloadWriter::new();
    writer.u32(u32::try_from(entries.len()).expect("lampas dedup index fits the capture format"));
    for (key, offset) in entries {
        writer.bytes(key);
        writer.u64(*offset);
    }
    writer.finish()
}

pub(crate) fn chunk_record(id: crate::chunk::ChunkId, payload: &[u8]) -> Vec<u8> {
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

pub(crate) fn temporary_path(destination: &Path) -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut temporary = OsString::from(destination.as_os_str());
    temporary.push(format!(".{}.{sequence}.part", std::process::id()));
    PathBuf::from(temporary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::ids;
    use crate::header::HEADER_LEN;
    use crate::policy::Category;
    use crate::spool::{ChunkSpool, SpoolTarget};
    use std::io::ErrorKind;

    #[test]
    fn encode_reports_storage_full_mid_stream() {
        let destination = std::env::temp_dir().join("lampas-writer-storage-full.lcap");
        let _ = std::fs::remove_file(&destination);
        let target = SpoolTarget::temporary();
        let mut spool = ChunkSpool::new(&target);
        spool
            .push(ids::COMMAND, Category::Command, b"payload")
            .unwrap();
        let sections = [Section {
            kind: SectionKind::Objects,
            spool: &spool,
        }];
        let writer = crate::live::LiveWriter::with_limits(
            &destination,
            GraphicsApi::Vulkan,
            &[SectionKind::Objects],
            None,
            Some(Limits {
                fault_bytes: Some(HEADER_LEN as u64 + 8),
                budget_bytes: None,
            }),
            None,
        );
        match writer.finish(&sections) {
            Err(Error::Io(error)) => assert_eq!(error.kind(), ErrorKind::StorageFull),
            _ => panic!("disk full must surface as an io error"),
        }
        assert!(!destination.exists());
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
        let destination = std::env::temp_dir().join("lampas-writer-drop.lcap");
        let prefix = format!("{}.", destination.file_name().unwrap().to_string_lossy());
        let writer = crate::live::LiveWriter::with_limits(
            &destination,
            GraphicsApi::Vulkan,
            &[SectionKind::Contents],
            Some(SectionKind::Contents),
            Some(Limits {
                fault_bytes: None,
                budget_bytes: None,
            }),
            None,
        );
        writer
            .content()
            .push(ids::WARNING, Category::Metadata, b"temporary")
            .unwrap();
        let temporary = std::fs::read_dir(destination.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(&prefix))
                    && path
                        .extension()
                        .is_some_and(|extension| extension == "part")
            })
            .expect("the live writer creates its temporary file beside the destination");
        assert!(temporary.exists());
        drop(writer);
        assert!(!temporary.exists());
        assert!(!destination.exists());
    }
}
