use std::collections::{BTreeMap, HashSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use lampas_core::GraphicsApi;
use xxhash_rust::xxh3::Xxh3;

use crate::chunk::{END_PAYLOAD_LEN, MAX_CHUNK_BYTES, ids};
use crate::error::Error;
use crate::header::DigestScheme;
use crate::header::{FormatVersion, Header};
use crate::policy::Category;
use crate::section::{SectionDirectory, SectionEntry, SectionKind};
use crate::spool::{ChunkSpool, DEDUP_KEY_BYTES, DedupBlock, Encoded, chunk_header};
use crate::stream::{CHUNK_HEADER_LEN, MAX_FRAGMENT_BYTES, StreamStats};
use crate::writer::{
    Limits, Section, Sink, Written, chunk_record, dedup_index_payload, publish, temporary_path,
};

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
    version: FormatVersion,
    kinds: Vec<SectionKind>,
    content_kind: Option<SectionKind>,
    limits: Option<Limits>,
    budget: Option<u64>,
    sink: Option<Sink>,
    position: u64,
    directory_len: usize,
    entries: BTreeMap<SectionKind, SectionEntry>,
    section_digests: BTreeMap<SectionKind, [u8; 16]>,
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
    hasher: Xxh3,
}

impl LiveWriter {
    pub fn new(
        destination: &Path,
        api: GraphicsApi,
        kinds: &[SectionKind],
        content_kind: Option<SectionKind>,
        budget: Option<u64>,
    ) -> Self {
        Self::build(
            destination,
            api,
            kinds,
            content_kind,
            None,
            budget,
            FormatVersion::LATEST,
        )
    }

    pub fn new_with_version(
        destination: &Path,
        api: GraphicsApi,
        kinds: &[SectionKind],
        content_kind: Option<SectionKind>,
        budget: Option<u64>,
        version: FormatVersion,
    ) -> Self {
        Self::build(destination, api, kinds, content_kind, None, budget, version)
    }

    pub(crate) fn with_limits_version(
        destination: &Path,
        api: GraphicsApi,
        kinds: &[SectionKind],
        content_kind: Option<SectionKind>,
        limits: Option<Limits>,
        budget: Option<u64>,
        version: FormatVersion,
    ) -> Self {
        Self::build(
            destination,
            api,
            kinds,
            content_kind,
            limits,
            budget,
            version,
        )
    }

    fn build(
        destination: &Path,
        api: GraphicsApi,
        kinds: &[SectionKind],
        content_kind: Option<SectionKind>,
        limits: Option<Limits>,
        budget: Option<u64>,
        version: FormatVersion,
    ) -> Self {
        Self {
            core: Arc::new(Mutex::new(Core {
                destination: destination.to_owned(),
                temporary: temporary_path(destination),
                api,
                version,
                kinds: kinds.to_vec(),
                content_kind,
                limits,
                budget,
                sink: None,
                position: version.header_len() as u64,
                directory_len: SectionDirectory::encoded_len(kinds.len()),
                entries: BTreeMap::new(),
                section_digests: BTreeMap::new(),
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

    pub fn push_dedup_run(
        &self,
        category: Category,
        key: [u8; 16],
        parts: &[&[u8]],
    ) -> Result<(), Error> {
        let data_len = parts.iter().map(|part| part.len()).sum::<usize>();
        let raw_len = DEDUP_KEY_BYTES
            .checked_add(data_len)
            .and_then(|raw| u32::try_from(raw).ok())
            .ok_or(Error::ChunkTooLarge {
                id: ids::DEDUP_BLOCK,
                size: data_len as u64,
            })?;
        if raw_len as usize > MAX_FRAGMENT_BYTES {
            return Err(Error::ChunkTooLarge {
                id: ids::DEDUP_BLOCK,
                size: raw_len as u64,
            });
        }
        let compressed = crate::policy::compress_parts(category, parts)?;
        let stored_data_len = compressed.as_ref().map_or(data_len, Vec::len);
        let stored_len = DEDUP_KEY_BYTES
            .checked_add(stored_data_len)
            .and_then(|stored| u32::try_from(stored).ok())
            .ok_or(Error::ChunkTooLarge {
                id: ids::DEDUP_BLOCK,
                size: stored_data_len as u64,
            })?;
        if u64::from(stored_len) > MAX_CHUNK_BYTES {
            return Err(Error::ChunkTooLarge {
                id: ids::DEDUP_BLOCK,
                size: u64::from(stored_len),
            });
        }
        let mut hasher = Xxh3::new();
        hasher.update(&key);
        for part in parts {
            hasher.update(part);
        }
        let header = chunk_header(
            ids::DEDUP_BLOCK,
            category,
            0,
            false,
            false,
            raw_len,
            hasher.digest(),
            stored_len,
            compressed.is_some(),
        );
        let mut core = lock(&self.core);
        core.ensure_open()?;
        core.start_content()?;
        let offset = core.position;
        let write = |sink: &mut crate::writer::Sink| -> std::io::Result<()> {
            sink.write_all(&header)?;
            sink.write_all(&key)?;
            match &compressed {
                Some(stored) => sink.write_all(stored),
                None => {
                    for part in parts {
                        sink.write_all(part)?;
                    }
                    Ok(())
                }
            }
        };
        let outcome = write(core.sink.as_mut().expect("lampas live writer stays open"));
        if let Err(error) = outcome {
            core.failed = true;
            return Err(error.into());
        }
        core.position = core
            .position
            .saturating_add((CHUNK_HEADER_LEN + DEDUP_KEY_BYTES + stored_data_len) as u64);
        let content = core
            .content
            .as_mut()
            .expect("lampas content writes begin after the content section opens");
        content.chunks = content.chunks.saturating_add(1);
        content.hasher.update(&header);
        content.hasher.update(&key);
        match &compressed {
            Some(stored) => content.hasher.update(stored),
            None => {
                for part in parts {
                    content.hasher.update(part);
                }
            }
        }
        content.stats.account(
            category,
            u64::from(raw_len),
            u64::from(stored_len),
            compressed.is_some(),
        );
        content.stats.account_dedup(
            u64::from(raw_len.saturating_sub(16)),
            u64::from(stored_len.saturating_sub(16)),
        );
        content
            .stats
            .account_dedup_reference(data_len as u64, false);
        if content.seen.insert(key) {
            content.dedup.push((key, offset));
        }
        Ok(())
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
        let header = Header::new(
            self.version,
            self.api,
            DigestScheme::Sections,
            u32::try_from(self.directory_len)
                .expect("lampas section directory fits the capture format"),
        );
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
        self.position = self.version.header_len() as u64 + record.len() as u64;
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
            hasher: Xxh3::new(),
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
        content.hasher.update(&encoded.bytes);
        content.chunks = content.chunks.saturating_add(1);
        content.stats.account(
            encoded.category,
            encoded.raw,
            encoded.stored,
            encoded.compressed,
        );
        let reused = encoded
            .dedup_key
            .is_some_and(|key| content.seen.contains(&key));
        if encoded.dedup_key.is_some() {
            content.stats.account_dedup(
                encoded.raw.saturating_sub(16),
                encoded.stored.saturating_sub(16),
            );
            content
                .stats
                .account_dedup_reference(encoded.raw.saturating_sub(16), reused);
        }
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
            self.section_digests.insert(kind, crate::digest::empty());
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
            content.hasher.update(&record);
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
        let digest = content.hasher.digest128().to_le_bytes();
        self.entries.insert(
            kind,
            SectionEntry {
                kind,
                offset: content.base,
                length,
                chunks: content.chunks,
            },
        );
        self.section_digests.insert(kind, digest);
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
        let mut hasher = Xxh3::new();
        let outcome = section.spool.write_to(
            self.sink
                .as_mut()
                .expect("lampas live writer opens before appending"),
            &mut hasher,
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
                hasher.update(&record);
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
        self.section_digests
            .insert(section.kind, hasher.digest128().to_le_bytes());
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
        let header_len = self.version.header_len();
        let directory = SectionDirectory::new(entries)?;
        let start = header_len as u64 + (CHUNK_HEADER_LEN + self.directory_len) as u64;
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
        if let Err(error) = sink.seek(header_len as u64 + 16) {
            self.failed = true;
            return Err(error.into());
        }
        let checksum = xxhash_rust::xxh3::xxh3_64(&payload).to_le_bytes();
        if let Err(error) = sink.write_all(&checksum) {
            self.failed = true;
            return Err(error.into());
        }
        if let Err(error) = sink.seek((header_len + CHUNK_HEADER_LEN) as u64) {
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
        let header = Header::new(
            self.version,
            self.api,
            DigestScheme::Sections,
            u32::try_from(self.directory_len)
                .expect("lampas section directory fits the capture format"),
        );
        let mut prefix = header.encode();
        prefix.extend_from_slice(&chunk_record(ids::SECTION_DIRECTORY, &payload));
        let mut digests = Vec::with_capacity(directory.entries().len());
        for entry in directory.entries() {
            let digest = *self
                .section_digests
                .get(&entry.kind)
                .ok_or(Error::SectionMissing(entry.kind.name()))?;
            digests.push((entry.kind, entry.chunks, entry.length, digest));
        }
        let digest = crate::digest::root(&prefix, digests);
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

fn lock(core: &Arc<Mutex<Core>>) -> MutexGuard<'_, Core> {
    core.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
