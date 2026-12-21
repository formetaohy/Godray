use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::error::Error;
use crate::live::LiveWriter;
use crate::policy::Category;
use crate::raw::RawFile;
use crate::section::SectionKind;
use crate::spool::{ChunkSpool, SpoolTarget};
use crate::writer::Section;
use crate::{ChunkId, ids};

static APPEND_LOCK: Mutex<()> = Mutex::new(());

pub fn append_record(
    path: &Path,
    section: SectionKind,
    id: ChunkId,
    category: Category,
    payload: &[u8],
) -> Result<(), Error> {
    append_records(path, section, &[(id, category, payload)])
}

pub fn append_records(
    path: &Path,
    section: SectionKind,
    records: &[(ChunkId, Category, &[u8])],
) -> Result<(), Error> {
    let _guard = APPEND_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut source = RawFile::open(path)?;
    let api = source.api;
    let version = source.version();
    let directory = source.directory.clone();
    let kinds: Vec<SectionKind> = directory.entries().iter().map(|entry| entry.kind).collect();
    if !kinds.contains(&section) {
        return Err(Error::SectionMissing(section.name()));
    }
    let target = temporary_path(path);
    let _ = std::fs::remove_file(&target);
    let spool_target = SpoolTarget::beside(&target);
    let mut spools: Vec<(SectionKind, ChunkSpool)> = Vec::with_capacity(kinds.len());
    for kind in &kinds {
        let mut spool = ChunkSpool::new(&spool_target);
        if let Some(entry) = directory.find(*kind) {
            for chunk in source.scan(entry)? {
                if *kind == SectionKind::Contents && chunk.id == ids::DEDUP_INDEX {
                    continue;
                }
                let bytes = source.read_range(chunk.offset, chunk.end() - chunk.offset)?;
                spool.append_verbatim(&chunk, &bytes)?;
            }
        }
        if *kind == section {
            for (id, category, payload) in records {
                spool.push(*id, *category, payload)?;
            }
        }
        spools.push((*kind, spool));
    }
    let sections: Vec<Section<'_>> = spools
        .iter()
        .map(|(kind, spool)| Section { kind: *kind, spool })
        .collect();
    let writer = LiveWriter::new_with_version(&target, api, &kinds, None, None, version);
    let outcome = writer
        .finish(&sections)
        .and_then(|_| replace_file(&target, path));
    if outcome.is_err() {
        let _ = std::fs::remove_file(&target);
    }
    outcome
}

fn temporary_path(destination: &Path) -> PathBuf {
    let mut temporary = OsString::from(destination.as_os_str());
    temporary.push(format!(".append.{}.part", std::process::id()));
    PathBuf::from(temporary)
}

fn replace_file(temporary: &Path, destination: &Path) -> Result<(), Error> {
    #[cfg(not(windows))]
    {
        std::fs::rename(temporary, destination)?;
        Ok(())
    }
    #[cfg(windows)]
    {
        let mut backup = OsString::from(destination.as_os_str());
        backup.push(".replace");
        let backup = PathBuf::from(backup);
        let _ = std::fs::remove_file(&backup);
        std::fs::rename(destination, &backup)?;
        if let Err(error) = std::fs::rename(temporary, destination) {
            let _ = std::fs::rename(&backup, destination);
            return Err(error.into());
        }
        let _ = std::fs::remove_file(&backup);
        Ok(())
    }
}
