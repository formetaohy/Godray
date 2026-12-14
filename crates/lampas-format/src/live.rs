use std::collections::{BTreeMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use lampas_core::GraphicsApi;
use xxhash_rust::xxh3::Xxh3;

use crate::chunk::{END_PAYLOAD_LEN, ids};
use crate::error::Error;
use crate::header::{HEADER_LEN, Header};
use crate::policy::Category;
use crate::section::{SectionDirectory, SectionEntry, SectionKind};
use crate::spool::{ChunkSpool, DedupBlock, Encoded};
use crate::stream::{CHUNK_HEADER_LEN, StreamStats};
use crate::writer::{
    Limits, Section, Sink, Written, chunk_record, dedup_index_payload, publish, temporary_path,
};

const HASH_BLOCK_BYTES: usize = 4 << 20;

pub struct LiveWriter {
    core: Arc<Mutex<Core>>,
}

#[derive(Clone)]
pub struct ContentStream {
    core: Arc<Mutex<Core>>,
}

struct Core {
    destination: PathBuf,
    temporary: PathBuf,
    api: GraphicsApi,
    kinds: Vec<SectionKind>,
    content_kind: Option<SectionKind>,
    limits: Option<Limits>,
    budget: Option<u64>,
    sink: Option<Sink>,
    position: u64,
    directory_len: usize,
    entries: BTreeMap<SectionKind, SectionEntry>,
    content: Option<ContentState>,
    stats: StreamStats,
    committed: bool,
    failed: bool,
}

struct ContentState {
    base: u64,
    chunks: u64,
    stats: StreamStats,
    dedup: Vec<([u8; 16], u64)>,
    seen: HashSet<[u8; 16]>,
}

impl LiveWriter {
    pub fn new(
        destination: &Path,
        api: GraphicsApi,
        kinds: &[SectionKind],
        content_kind: Option<SectionKind>,
        budget: Option<u64>,
    ) -> Self {
        Self::with_limits(destination, api, kinds, content_kind, None, budget)
    }

    pub(crate) fn with_limits(
        destination: &Path,
        api: GraphicsApi,
        kinds: &[SectionKind],
        content_kind: Option<SectionKind>,
        limits: Option<Limits>,
        budget: Option<u64>,
    ) -> Self {
        Self {
            core: Arc::new(Mutex::new(Core {
                destination: destination.to_owned(),
                temporary: temporary_path(destination),
                api,
                kinds: kinds.to_vec(),
                content_kind,
                limits,
                budget,
                sink: None,
                position: HEADER_LEN as u64,
                directory_len: SectionDirectory::encoded_len(kinds.len()),
                entries: BTreeMap::new(),
                content: None,
                stats: StreamStats::default(),
                committed: false,
                failed: false,
            })),
        }
    }

    pub fn content(&self) -> ContentStream {
        ContentStream {
            core: Arc::clone(&self.core),
        }
    }

    pub fn finish(&self, sections: &[Section<'_>]) -> Result<Written, Error> {
        let mut core = lock(&self.core);
        core.finish(sections)
    }

    pub fn abort(&self) {
        let mut core = lock(&self.core);
        core.abort();
    }
}

impl ContentStream {
    pub fn push(
        &self,
        id: crate::chunk::ChunkId,
        category: Category,
        payload: &[u8],
    ) -> Result<(), Error> {
        let encoded = ChunkSpool::encode(id, category, payload)?;
        self.push_encoded_group(encoded)
    }

    pub fn push_group(
        &self,
        chunks: &[(crate::chunk::ChunkId, Category, Vec<u8>)],
    ) -> Result<(), Error> {
        let mut encoded = Vec::new();
        for (id, category, payload) in chunks {
            encoded.extend(ChunkSpool::encode(*id, *category, payload)?);
        }
        self.push_encoded_group(encoded)
    }

    pub fn push_dedup_block(&self, category: Category, block: DedupBlock<'_>) -> Result<(), Error> {
        let encoded = ChunkSpool::encode_dedup_block(category, block)?;
        self.push_encoded_group(vec![encoded])
    }

    fn push_encoded_group(&self, encoded: Vec<Encoded>) -> Result<(), Error> {
        let mut core = lock(&self.core);
        core.ensure_open()?;
        core.start_content()?;
        for unit in encoded {
            core.write_content(unit)?;
        }
        Ok(())
    }
}

impl Core {
    fn ensure_healthy(&self) -> Result<(), Error> {
        match self.failed {
            true => Err(Error::StreamFaulted),
            false => Ok(()),
        }
    }

    fn ensure_open(&mut self) -> Result<(), Error> {
        self.ensure_healthy()?;
        if self.sink.is_some() {
            return Ok(());
        }
        if self.destination.exists() {
            return Err(Error::DestinationExists(self.destination.clone()));
        }
        let limits = match self.limits {
            Some(limits) => limits,
            None => Limits::with_budget(self.budget)?,
        };
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&self.temporary)?;
        let mut sink = Sink::new(file, limits);
        let header = Header {
            api: self.api,
            directory_len: u32::try_from(self.directory_len)
                .expect("lampas section directory fits the capture format"),
        };
        if let Err(error) = sink.write_all(&header.encode()) {
            self.failed = true;
            return Err(error.into());
        }
        let placeholder = vec![0u8; self.directory_len];
        let record = chunk_record(ids::SECTION_DIRECTORY, &placeholder);
        if let Err(error) = sink.write_all(&record) {
            self.failed = true;
            return Err(error.into());
        }
        self.position = HEADER_LEN as u64 + record.len() as u64;
        self.stats = StreamStats {
            chunks: 1,
            raw_bytes: self.directory_len as u64,
            stored_bytes: record.len() as u64,
            metadata_chunks: 1,
            ..StreamStats::default()
        };
        self.sink = Some(sink);
        Ok(())
    }

    fn start_content(&mut self) -> Result<(), Error> {
        let Some(kind) = self.content_kind else {
            return Err(Error::ContentSectionMissing);
        };
        if self.content.is_some() {
            return Ok(());
        }
        if !self.entries.is_empty() {
            return Err(Error::SectionOrder(kind.name()));
        }
        self.content = Some(ContentState {
            base: self.position,
            chunks: 0,
            stats: StreamStats::default(),
            dedup: Vec::new(),
            seen: HashSet::new(),
        });
        Ok(())
    }

    fn write_content(&mut self, encoded: Encoded) -> Result<(), Error> {
        self.ensure_healthy()?;
        let content = self
            .content
            .as_mut()
            .expect("lampas content writes begin after the content section opens");
        let offset = self.position;
        if let Some(sink) = self.sink.as_mut()
            && let Err(error) = sink.write_all(&encoded.bytes)
        {
            self.failed = true;
            return Err(error.into());
        }
        self.position = self.position.saturating_add(encoded.bytes.len() as u64);
        content.chunks = content.chunks.saturating_add(1);
        content.stats.account(
            encoded.category,
            encoded.raw,
            encoded.stored,
            encoded.compressed,
        );
        if let Some(key) = encoded.dedup_key
            && content.seen.insert(key)
        {
            content.dedup.push((key, offset));
        }
        Ok(())
    }

    fn seal_content(&mut self) -> Result<(), Error> {
        let Some(kind) = self.content_kind else {
            return Ok(());
        };
        self.start_content()?;
        let content = self
            .content
            .as_ref()
            .expect("lampas content section starts before it seals");
        if content.chunks == 0 {
            let base = content.base;
            self.entries.entry(kind).or_insert(SectionEntry {
                kind,
                offset: base,
                length: 0,
                chunks: 0,
            });
            return Ok(());
        }
        let mut dedup = content.dedup.clone();
        dedup.sort_by_key(|(key, _)| *key);
        if !dedup.is_empty() {
            let payload = dedup_index_payload(&dedup);
            let record = chunk_record(ids::DEDUP_INDEX, &payload);
            if let Some(sink) = self.sink.as_mut()
                && let Err(error) = sink.write_all(&record)
            {
                self.failed = true;
                return Err(error.into());
            }
            self.position = self.position.saturating_add(record.len() as u64);
            let content = self
                .content
                .as_mut()
                .expect("lampas content section stays open while it seals");
            content.chunks = content.chunks.saturating_add(1);
            content.stats.account(
                Category::Metadata,
                payload.len() as u64,
                payload.len() as u64,
                false,
            );
        }
        let content = self
            .content
            .as_ref()
            .expect("lampas content section stays open while it seals");
        let length = self.position.saturating_sub(content.base);
        self.entries.insert(
            kind,
            SectionEntry {
                kind,
                offset: content.base,
                length,
                chunks: content.chunks,
            },
        );
        let stats = content.stats;
        self.stats.merge(&stats);
        Ok(())
    }

    fn append_section(&mut self, section: &Section<'_>) -> Result<(), Error> {
        self.ensure_healthy()?;
        if !self.kinds.contains(&section.kind) {
            return Err(Error::SectionOrder(section.kind.name()));
        }
        if Some(section.kind) == self.content_kind {
            return Err(Error::SectionOrder(section.kind.name()));
        }
        if self.entries.contains_key(&section.kind) {
            return Err(Error::duplicate_section(section.kind));
        }
        if self.content_kind.is_some() && self.content.is_none() {
            return Err(Error::SectionOrder(section.kind.name()));
        }
        let offset = self.position;
        let outcome = section.spool.write_to_unhashed(
            self.sink
                .as_mut()
                .expect("lampas live writer opens before appending"),
        );
        if let Err(error) = outcome {
            self.failed = true;
            return Err(error);
        }
        self.position = self.position.saturating_add(section.spool.len());
        let mut chunks = u64::from(section.spool.chunk_count());
        if section.kind == SectionKind::Contents {
            let dedup = section.spool.dedup_index();
            if !dedup.is_empty() {
                let located: Vec<([u8; 16], u64)> = dedup
                    .iter()
                    .map(|(key, spool_offset)| (*key, offset + spool_offset))
                    .collect();
                let payload = dedup_index_payload(&located);
                let record = chunk_record(ids::DEDUP_INDEX, &payload);
                if let Some(sink) = self.sink.as_mut()
                    && let Err(error) = sink.write_all(&record)
                {
                    self.failed = true;
                    return Err(error.into());
                }
                self.position = self.position.saturating_add(record.len() as u64);
                chunks = chunks.saturating_add(1);
                let mut stats = *section.spool.stats();
                stats.account(
                    Category::Metadata,
                    payload.len() as u64,
                    payload.len() as u64,
                    false,
                );
                self.stats.merge(&stats);
            } else {
                self.stats.merge(section.spool.stats());
            }
        } else {
            self.stats.merge(section.spool.stats());
        }
        self.entries.insert(
            section.kind,
            SectionEntry {
                kind: section.kind,
                offset,
                length: self.position.saturating_sub(offset),
                chunks,
            },
        );
        Ok(())
    }

    fn finish(&mut self, sections: &[Section<'_>]) -> Result<Written, Error> {
        if self.committed {
            return Err(Error::WriterFinished);
        }
        if let Some(kind) = self.content_kind
            && !self.kinds.contains(&kind)
        {
            return Err(Error::SectionMissing(kind.name()));
        }
        self.ensure_open()?;
        self.seal_content()?;
        for section in sections {
            self.append_section(section)?;
        }
        for kind in &self.kinds {
            if !self.entries.contains_key(kind) {
                return Err(Error::SectionMissing(kind.name()));
            }
        }
        let mut entries = Vec::with_capacity(self.kinds.len());
        for kind in &self.kinds {
            let entry = self
                .entries
                .get(kind)
                .copied()
                .ok_or(Error::SectionMissing(kind.name()))?;
            entries.push(entry);
        }
        let directory = SectionDirectory::new(entries)?;
        let start = HEADER_LEN as u64 + (CHUNK_HEADER_LEN + self.directory_len) as u64;
        directory.require_layout(start)?;
        let payload = {
            let mut writer = lampas_core::binary::Writer::new();
            directory.encode(&mut writer)?;
            writer.finish()
        };
        if payload.len() != self.directory_len {
            return Err(Error::SectionOrder("directory"));
        }
        let sink = self.sink.as_mut().expect("lampas live writer stays open");
        if let Err(error) = sink.seek(HEADER_LEN as u64 + 16) {
            self.failed = true;
            return Err(error.into());
        }
        let checksum = xxhash_rust::xxh3::xxh3_64(&payload).to_le_bytes();
        if let Err(error) = sink.write_all(&checksum) {
            self.failed = true;
            return Err(error.into());
        }
        if let Err(error) = sink.seek((HEADER_LEN + CHUNK_HEADER_LEN) as u64) {
            self.failed = true;
            return Err(error.into());
        }
        if let Err(error) = sink.write_all(&payload) {
            self.failed = true;
            return Err(error.into());
        }
        if let Err(error) = sink.seek(self.position) {
            self.failed = true;
            return Err(error.into());
        }
        if let Err(error) = sink.flush() {
            self.failed = true;
            return Err(error.into());
        }
        let digest = match hash_file(&self.temporary, self.position) {
            Ok(digest) => digest,
            Err(error) => {
                self.failed = true;
                return Err(error);
            }
        };
        let declared = 1 + self.entries.values().map(|entry| entry.chunks).sum::<u64>();
        let mut end = lampas_core::binary::Writer::new();
        end.u64(declared);
        end.bytes(&digest);
        let end = end.finish();
        debug_assert_eq!(end.len(), END_PAYLOAD_LEN as usize);
        let record = chunk_record(ids::END, &end);
        if let Err(error) = sink.write_all(&record) {
            self.failed = true;
            return Err(error.into());
        }
        if let Err(error) = sink.sync_all() {
            self.failed = true;
            return Err(error.into());
        }
        publish(&self.temporary, &self.destination)?;
        self.committed = true;
        Ok(Written {
            path: self.destination.clone(),
            stats: self.stats,
        })
    }

    fn abort(&mut self) {
        self.failed = true;
        self.sink = None;
        let _ = std::fs::remove_file(&self.temporary);
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        if !self.committed {
            self.sink = None;
            let _ = std::fs::remove_file(&self.temporary);
        }
    }
}

fn hash_file(path: &Path, len: u64) -> Result<[u8; 16], Error> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut hasher = Xxh3::new();
    let mut buffer = vec![0u8; HASH_BLOCK_BYTES];
    let mut remaining = len;
    while remaining > 0 {
        let want = remaining.min(HASH_BLOCK_BYTES as u64) as usize;
        reader.read_exact(&mut buffer[..want])?;
        hasher.update(&buffer[..want]);
        remaining -= want as u64;
    }
    Ok(hasher.digest128().to_le_bytes())
}

fn lock(core: &Arc<Mutex<Core>>) -> MutexGuard<'_, Core> {
    core.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_path(name: &str) -> PathBuf {
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "lampas-live-{name}-{}-{sequence}.lcap",
            std::process::id()
        ))
    }

    #[test]
    fn live_sections_are_contiguous_and_round_trip() {
        let path = unique_path("roundtrip");
        let writer = LiveWriter::new(
            &path,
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
            .push(ids::CONTENT_HEADER, Category::Metadata, b"header")
            .unwrap();
        content
            .push(ids::CONTENT, Category::Texture, b"payload")
            .unwrap();
        let target = crate::spool::SpoolTarget::beside(&path);
        let mut objects = ChunkSpool::new(&target);
        objects
            .push(ids::WARNING, Category::Metadata, b"warning")
            .unwrap();
        let empty = ChunkSpool::new(&target);
        let written = writer
            .finish(&[
                Section {
                    kind: SectionKind::Objects,
                    spool: &objects,
                },
                Section {
                    kind: SectionKind::Recordings,
                    spool: &empty,
                },
                Section {
                    kind: SectionKind::Frames,
                    spool: &empty,
                },
            ])
            .unwrap();
        assert_eq!(written.path, path);
        let reader =
            crate::reader::CaptureReader::open(&path, crate::reader::Verification::Complete)
                .unwrap();
        let directory_len = SectionDirectory::encoded_len(4);
        assert_eq!(
            reader
                .directory()
                .find(SectionKind::Contents)
                .unwrap()
                .offset,
            HEADER_LEN as u64 + (CHUNK_HEADER_LEN + directory_len) as u64
        );
        drop(reader);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn empty_live_content_section_round_trips() {
        let path = unique_path("empty-content");
        let writer = LiveWriter::new(
            &path,
            GraphicsApi::Vulkan,
            &[SectionKind::Contents, SectionKind::Objects],
            Some(SectionKind::Contents),
            None,
        );
        let target = crate::spool::SpoolTarget::beside(&path);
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
        let reader =
            crate::reader::CaptureReader::open(&path, crate::reader::Verification::Complete)
                .unwrap();
        assert_eq!(
            reader
                .directory()
                .find(SectionKind::Contents)
                .unwrap()
                .length,
            0
        );
        drop(reader);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn interleaved_content_items_keep_their_header_pairs() {
        let path = unique_path("interleaved");
        let writer = LiveWriter::new(
            &path,
            GraphicsApi::Vulkan,
            &[SectionKind::Contents],
            Some(SectionKind::Contents),
            None,
        );
        let content = writer.content();
        content
            .push_dedup_block(Category::Texture, DedupBlock::new(b"alpha-block"))
            .unwrap();
        let header = |resource: u32| {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&resource.to_le_bytes());
            bytes.extend_from_slice(&7u32.to_le_bytes());
            bytes.push(0);
            bytes
        };
        content
            .push_group(&[
                (ids::CONTENT_HEADER, Category::Texture, header(11)),
                (ids::CONTENT_SUMMARY, Category::Texture, vec![0; 8]),
                (ids::CONTENT, Category::Texture, b"manifest-alpha".to_vec()),
            ])
            .unwrap();
        content
            .push_dedup_block(Category::Texture, DedupBlock::new(b"beta-block"))
            .unwrap();
        content
            .push_group(&[
                (ids::CONTENT_HEADER, Category::Texture, header(12)),
                (ids::CONTENT_SUMMARY, Category::Texture, vec![0; 8]),
                (ids::CONTENT, Category::Texture, b"manifest-beta".to_vec()),
            ])
            .unwrap();
        writer.finish(&[]).unwrap();
        let mut reader =
            crate::reader::CaptureReader::open(&path, crate::reader::Verification::Content)
                .unwrap();
        let locations = reader.collect_content().unwrap();
        assert_eq!(locations.len(), 2);
        assert_eq!(locations[0].resource, 11);
        assert_eq!(locations[1].resource, 12);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn abort_removes_the_temporary_file() {
        let path = unique_path("abort");
        let writer = LiveWriter::new(
            &path,
            GraphicsApi::Vulkan,
            &[SectionKind::Contents],
            Some(SectionKind::Contents),
            None,
        );
        {
            let mut core = lock(&writer.core);
            core.ensure_open().unwrap();
        }
        let temporary = lock(&writer.core).temporary.clone();
        assert!(temporary.exists());
        writer.abort();
        assert!(!temporary.exists());
        assert!(!path.exists());
    }
}
