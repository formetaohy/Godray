use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use xxhash_rust::xxh3::Xxh3;

use crate::chunk::{ChunkId, MAX_CHUNK_BYTES};
use crate::error::Error;
use crate::policy::{self, Category};
use crate::reader::{RawHeader, decode_payload, parse_raw_header, validate_chunk_sizes};
use crate::stream::{
    CATEGORY_SHIFT, CHUNK_HEADER_LEN, FLAG_COMPRESSED, FLAG_FRAGMENT, MAX_FRAGMENT_BYTES,
    MAX_RECORD_BYTES, Record, StreamStats,
};

const SPOOL_PART_BYTES: usize = 4 << 20;
const SPOOL_THRESHOLD_BYTES: usize = SPOOL_PART_BYTES;
const COPY_BLOCK_BYTES: usize = 1 << 20;
const PARALLEL_THRESHOLD_BYTES: usize = 4 << 20;
const STREAM_BATCH_BYTES: usize = 64 << 20;
const STREAM_FRAGMENT_BYTES: usize = MAX_FRAGMENT_BYTES;
pub(crate) const DEDUP_KEY_BYTES: usize = 16;

#[derive(Debug)]
struct SpoolBudget {
    limit: u64,
    used: AtomicU64,
}

impl SpoolBudget {
    fn new(limit: u64) -> Self {
        Self {
            limit,
            used: AtomicU64::new(0),
        }
    }

    fn charge(&self, bytes: u64) -> bool {
        let mut used = self.used.load(Ordering::Relaxed);
        loop {
            let next = used.saturating_add(bytes);
            if next > self.limit {
                return false;
            }
            match self
                .used
                .compare_exchange_weak(used, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return true,
                Err(current) => used = current,
            }
        }
    }

    fn release(&self, bytes: u64) {
        self.used.fetch_sub(bytes, Ordering::Relaxed);
    }
}

#[derive(Clone, Debug)]
pub struct SpoolTarget {
    base: Arc<PathBuf>,
    budget: Option<Arc<SpoolBudget>>,
}

impl SpoolTarget {
    pub fn cleanup_temporary_process(pid: u32) {
        let prefix = format!("godray-{pid}.");
        let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(&prefix) && name.ends_with(".part") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    pub fn cleanup_stale_temporary(alive: impl Fn(u32) -> bool) {
        let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Some(rest) = name.strip_prefix("godray-") else {
                continue;
            };
            if !name.ends_with(".part") {
                continue;
            }
            let Some((pid, suffix)) = rest.split_once('.') else {
                continue;
            };
            if suffix.is_empty() || !suffix.ends_with(".part") {
                continue;
            }
            let Ok(pid) = pid.parse::<u32>() else {
                continue;
            };
            if !alive(pid) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    pub fn beside(destination: &Path) -> Self {
        Self::beside_limited(destination, None)
    }

    pub fn beside_limited(destination: &Path, max_bytes: Option<u64>) -> Self {
        let mut base = destination.as_os_str().to_owned();
        base.push(".spool");
        Self {
            base: Arc::new(PathBuf::from(base)),
            budget: max_bytes.map(|limit| Arc::new(SpoolBudget::new(limit))),
        }
    }

    pub fn temporary() -> Self {
        Self {
            base: Arc::new(std::env::temp_dir().join(format!("godray-{}", std::process::id()))),
            budget: None,
        }
    }

    fn budget(&self) -> Option<&SpoolBudget> {
        self.budget.as_deref()
    }

    fn shares_budget(&self, other: &Self) -> bool {
        match (&self.budget, &other.budget) {
            (None, None) => true,
            (Some(left), Some(right)) => Arc::ptr_eq(left, right),
            _ => false,
        }
    }

    fn reserve(&self) -> PathBuf {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let mut path = self.base.as_os_str().to_owned();
        path.push(format!(".{sequence}.part"));
        PathBuf::from(path)
    }
}

enum Part {
    Bytes(Vec<u8>),
    File { path: PathBuf, len: u64 },
}

impl Drop for Part {
    fn drop(&mut self) {
        if let Self::File { path, .. } = self {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Part {
    fn len(&self) -> u64 {
        match self {
            Self::Bytes(bytes) => bytes.len() as u64,
            Self::File { len, .. } => *len,
        }
    }

    fn write_to<W: Write>(&self, sink: &mut W, hasher: &mut Xxh3) -> Result<(), Error> {
        match self {
            Self::Bytes(bytes) => {
                sink.write_all(bytes)?;
                hasher.update(bytes);
            }
            Self::File { path, len } => {
                let mut file = File::open(path)?;
                let mut buffer = vec![0u8; COPY_BLOCK_BYTES];
                let mut remaining = *len;
                while remaining > 0 {
                    let want = remaining.min(COPY_BLOCK_BYTES as u64) as usize;
                    file.read_exact(&mut buffer[..want])?;
                    sink.write_all(&buffer[..want])?;
                    hasher.update(&buffer[..want]);
                    remaining -= want as u64;
                }
            }
        }
        Ok(())
    }

    fn write_to_unhashed<W: Write>(&self, sink: &mut W) -> Result<(), Error> {
        match self {
            Self::Bytes(bytes) => sink.write_all(bytes)?,
            Self::File { path, len } => {
                let mut file = File::open(path)?;
                let mut buffer = vec![0u8; COPY_BLOCK_BYTES];
                let mut remaining = *len;
                while remaining > 0 {
                    let want = remaining.min(COPY_BLOCK_BYTES as u64) as usize;
                    file.read_exact(&mut buffer[..want])?;
                    sink.write_all(&buffer[..want])?;
                    remaining -= want as u64;
                }
            }
        }
        Ok(())
    }
}

enum Segment<'a> {
    Bytes(&'a [u8]),
    File(&'a Path, u64),
}

struct PartStream<'a> {
    segments: Vec<Segment<'a>>,
    index: usize,
    offset: usize,
    file: Option<File>,
    consumed: u64,
    total: u64,
}

impl<'a> PartStream<'a> {
    fn new(parts: &'a [Part], open: &'a [u8]) -> Self {
        let mut segments = Vec::with_capacity(parts.len() + 1);
        let mut total = 0u64;
        for part in parts {
            match part {
                Part::Bytes(bytes) => {
                    segments.push(Segment::Bytes(bytes));
                    total = total.saturating_add(bytes.len() as u64);
                }
                Part::File { path, len } => {
                    segments.push(Segment::File(path, *len));
                    total = total.saturating_add(*len);
                }
            }
        }
        if !open.is_empty() {
            segments.push(Segment::Bytes(open));
            total = total.saturating_add(open.len() as u64);
        }
        Self {
            segments,
            index: 0,
            offset: 0,
            file: None,
            consumed: 0,
            total,
        }
    }

    fn remaining(&self) -> u64 {
        self.total.saturating_sub(self.consumed)
    }

    fn read_exact(&mut self, mut out: &mut [u8]) -> Result<(), Error> {
        while !out.is_empty() {
            let Some(segment) = self.segments.get(self.index) else {
                return Err(Error::MissingEnd);
            };
            match segment {
                Segment::Bytes(bytes) => {
                    if self.offset >= bytes.len() {
                        self.index += 1;
                        self.offset = 0;
                        continue;
                    }
                    let available = &bytes[self.offset..];
                    let count = available.len().min(out.len());
                    out[..count].copy_from_slice(&available[..count]);
                    self.offset += count;
                    self.consumed = self.consumed.saturating_add(count as u64);
                    out = &mut out[count..];
                }
                Segment::File(path, len) => {
                    let len = *len;
                    if self.file.is_none() {
                        self.file = Some(File::open(path)?);
                    }
                    let remaining = len.saturating_sub(self.offset as u64);
                    if remaining == 0 {
                        self.index += 1;
                        self.offset = 0;
                        self.file = None;
                        continue;
                    }
                    let count = remaining.min(out.len() as u64) as usize;
                    self.file
                        .as_mut()
                        .expect("spool file is open")
                        .read_exact(&mut out[..count])?;
                    self.offset += count;
                    self.consumed = self.consumed.saturating_add(count as u64);
                    out = &mut out[count..];
                }
            }
        }
        Ok(())
    }

    fn read_header(&mut self) -> Result<RawHeader, Error> {
        let mut raw = [0u8; CHUNK_HEADER_LEN];
        self.read_exact(&mut raw)?;
        parse_raw_header(&raw)
    }
}

struct Piece<'a> {
    id: ChunkId,
    category: Category,
    part: u16,
    last: bool,
    fragmented: bool,
    payload: &'a [u8],
}

pub struct Encoded {
    pub(crate) bytes: Vec<u8>,
    pub(crate) category: Category,
    pub(crate) raw: u64,
    pub(crate) stored: u64,
    pub(crate) compressed: bool,
    pub(crate) dedup_key: Option<[u8; 16]>,
}

#[derive(Clone, Copy, Debug)]
pub struct DedupBlock<'a> {
    data: &'a [u8],
    key: [u8; 16],
}

impl<'a> DedupBlock<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            key: xxhash_rust::xxh3::xxh3_128(data).to_le_bytes(),
        }
    }

    pub fn key(self) -> [u8; 16] {
        self.key
    }
}

pub struct ChunkSpool {
    target: SpoolTarget,
    parts: Vec<Part>,
    open: Vec<u8>,
    charged: u64,
    chunks: u32,
    stats: StreamStats,
    dedup_entries: Vec<([u8; 16], u64)>,
    dedup_seen: HashSet<[u8; 16]>,
    faulted: bool,
}

impl ChunkSpool {
    pub fn new(target: &SpoolTarget) -> Self {
        Self {
            target: target.clone(),
            parts: Vec::new(),
            open: Vec::new(),
            charged: 0,
            chunks: 0,
            stats: StreamStats::default(),
            dedup_entries: Vec::new(),
            dedup_seen: HashSet::new(),
            faulted: false,
        }
    }

    pub fn fork(&self) -> Self {
        Self::new(&self.target)
    }

    pub fn filter(&self, mut keep: impl FnMut(ChunkId, &[u8]) -> bool) -> Result<Self, Error> {
        self.ensure_healthy()?;
        let mut filtered = Self::new(&self.target);
        let mut stream = PartStream::new(&self.parts, &self.open);
        while stream.remaining() != 0 {
            let header = stream.read_header()?;
            validate_chunk_sizes(&header)?;
            let mut stored = vec![0u8; header.stored_len as usize];
            stream.read_exact(&mut stored)?;
            let payload = decode_payload(&header, stored)?;
            let (id, payload) = if header.flags & FLAG_FRAGMENT != 0 {
                if header.part != 0 {
                    return Err(Error::ChunkFlags { id: header.id });
                }
                let mut payload = payload;
                if !header.last {
                    let mut part = 1u16;
                    loop {
                        let next = stream.read_header()?;
                        validate_chunk_sizes(&next)?;
                        if next.id != header.id
                            || next.flags & FLAG_FRAGMENT == 0
                            || next.part != part
                        {
                            return Err(Error::ChunkFlags { id: next.id });
                        }
                        let mut stored = vec![0u8; next.stored_len as usize];
                        stream.read_exact(&mut stored)?;
                        let piece = decode_payload(&next, stored)?;
                        let total = (payload.len() as u64).saturating_add(piece.len() as u64);
                        if total > MAX_RECORD_BYTES {
                            return Err(Error::RecordTooLarge {
                                id: next.id,
                                size: total,
                                limit: MAX_RECORD_BYTES,
                            });
                        }
                        payload.extend_from_slice(&piece);
                        if next.last {
                            break;
                        }
                        part = part.checked_add(1).ok_or(Error::FragmentOverflow {
                            id: next.id,
                            part: u16::MAX,
                        })?;
                    }
                }
                (header.id, payload)
            } else {
                (header.id, payload)
            };
            if keep(id, &payload) {
                for encoded in Self::encode(id, header.category, &payload)? {
                    filtered.append_encoded(encoded)?;
                }
            }
        }
        Ok(filtered)
    }

    pub fn duplicate(&self) -> Result<Self, Error> {
        self.ensure_healthy()?;
        let mut copy = Self::new(&self.target);
        for part in &self.parts {
            match part {
                Part::Bytes(bytes) => copy.parts.push(Part::Bytes(bytes.clone())),
                Part::File { path, len } => {
                    let destination = copy.target.reserve();
                    copy.charge(*len)?;
                    if let Err(error) = std::fs::copy(path, &destination) {
                        let _ = std::fs::remove_file(&destination);
                        copy.refund(*len);
                        return Err(copy.fault(error.into()));
                    }
                    copy.parts.push(Part::File {
                        path: destination,
                        len: *len,
                    });
                }
            }
        }
        copy.open = self.open.clone();
        copy.chunks = self.chunks;
        copy.stats = self.stats;
        copy.dedup_entries = self.dedup_entries.clone();
        copy.dedup_seen = self.dedup_seen.clone();
        Ok(copy)
    }

    pub fn target(&self) -> &SpoolTarget {
        &self.target
    }

    pub fn stats(&self) -> &StreamStats {
        &self.stats
    }

    pub fn dedup_index(&self) -> Vec<([u8; 16], u64)> {
        let mut entries = self.dedup_entries.clone();
        entries.sort_by_key(|(key, _)| *key);
        entries
    }

    fn register_dedup(&mut self, key: [u8; 16], offset: u64) {
        if self.dedup_seen.insert(key) {
            self.dedup_entries.push((key, offset));
        }
    }

    pub fn chunk_count(&self) -> u32 {
        self.chunks
    }

    pub fn is_faulted(&self) -> bool {
        self.faulted
    }

    fn ensure_healthy(&self) -> Result<(), Error> {
        if self.faulted {
            Err(Error::StreamFaulted)
        } else {
            Ok(())
        }
    }

    fn fault(&mut self, error: Error) -> Error {
        self.faulted = true;
        error
    }

    fn charge(&mut self, bytes: u64) -> Result<(), Error> {
        if let Some(budget) = self.target.budget()
            && !budget.charge(bytes)
        {
            let limit = budget.limit;
            return Err(self.fault(Error::CaptureBudget { limit }));
        }
        self.charged = self.charged.saturating_add(bytes);
        Ok(())
    }

    fn refund(&mut self, bytes: u64) {
        if let Some(budget) = self.target.budget() {
            budget.release(bytes);
        }
        self.charged = self.charged.saturating_sub(bytes);
    }

    fn release_all(&mut self) {
        let charged = std::mem::take(&mut self.charged);
        if let Some(budget) = self.target.budget() {
            budget.release(charged);
        }
    }

    fn transfer_charge(&mut self, other: &mut Self) -> Result<(), Error> {
        if self.target.shares_budget(&other.target) {
            self.charged = self.charged.saturating_add(other.charged);
            other.charged = 0;
            return Ok(());
        }
        self.charge(other.charged)?;
        other.release_all();
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.chunks == 0
    }

    pub fn len(&self) -> u64 {
        let sealed: u64 = self.parts.iter().map(Part::len).sum();
        sealed + self.open.len() as u64
    }

    pub fn encode(id: ChunkId, category: Category, payload: &[u8]) -> Result<Vec<Encoded>, Error> {
        if payload.len() as u64 > MAX_RECORD_BYTES {
            return Err(Error::RecordTooLarge {
                id,
                size: payload.len() as u64,
                limit: MAX_RECORD_BYTES,
            });
        }
        if payload.len() <= STREAM_FRAGMENT_BYTES {
            let pieces = [Piece {
                id,
                category,
                part: 0,
                last: false,
                fragmented: false,
                payload,
            }];
            return encode_pieces(&pieces);
        }
        let mut encoded = Vec::new();
        let mut start = 0usize;
        let mut part = 0u16;
        while start < payload.len() {
            let end = (start + STREAM_FRAGMENT_BYTES).min(payload.len());
            let last = end == payload.len();
            let pieces = [Piece {
                id,
                category,
                part,
                last,
                fragmented: true,
                payload: &payload[start..end],
            }];
            encoded.extend(encode_pieces(&pieces)?);
            start = end;
            part = part.checked_add(1).ok_or(Error::RecordTooLarge {
                id,
                size: payload.len() as u64,
                limit: MAX_RECORD_BYTES,
            })?;
        }
        Ok(encoded)
    }

    pub fn push(&mut self, id: ChunkId, category: Category, payload: &[u8]) -> Result<(), Error> {
        for encoded in Self::encode(id, category, payload)? {
            self.append_encoded(encoded)?;
        }
        Ok(())
    }

    pub fn push_dedup_block(
        &mut self,
        category: Category,
        block: DedupBlock<'_>,
    ) -> Result<(), Error> {
        self.ensure_healthy()?;
        let encoded = Self::encode_dedup_block(category, block)?;
        self.append_encoded(encoded)
    }

    pub fn push_dedup_block_unique(
        &mut self,
        category: Category,
        block: DedupBlock<'_>,
    ) -> Result<bool, Error> {
        self.ensure_healthy()?;
        if self.dedup_seen.contains(&block.key()) {
            self.stats
                .account_dedup_reference(block.data.len() as u64, true);
            return Ok(false);
        }
        let encoded = Self::encode_dedup_block(category, block)?;
        self.append_encoded(encoded)?;
        Ok(true)
    }

    pub fn push_dedup_content(
        &mut self,
        category: Category,
        data: &[u8],
    ) -> Result<Vec<[u8; DEDUP_KEY_BYTES]>, Error> {
        let mut all = self.push_dedup_contents(&[(category, data)])?;
        Ok(all.pop().unwrap_or_default())
    }

    pub fn push_dedup_contents(
        &mut self,
        entries: &[(Category, &[u8])],
    ) -> Result<Vec<Vec<[u8; DEDUP_KEY_BYTES]>>, Error> {
        const BLOCK_BYTES: usize = 64 << 10;
        let total_blocks: usize = entries
            .iter()
            .map(|(_, data)| data.len().div_ceil(BLOCK_BYTES))
            .sum();
        if total_blocks <= 4 {
            let mut all_keys = Vec::with_capacity(entries.len());
            for (category, data) in entries {
                let mut keys = Vec::with_capacity(data.len().div_ceil(BLOCK_BYTES));
                for block in data.chunks(BLOCK_BYTES) {
                    let dedup = DedupBlock::new(block);
                    let key = dedup.key();
                    self.push_dedup_block_unique(*category, dedup)?;
                    keys.push(key);
                }
                all_keys.push(keys);
            }
            return Ok(all_keys);
        }
        let mut blocks: Vec<(Category, &[u8])> = Vec::with_capacity(total_blocks);
        let mut counts = Vec::with_capacity(entries.len());
        for (category, data) in entries {
            counts.push(data.len().div_ceil(BLOCK_BYTES));
            for block in data.chunks(BLOCK_BYTES) {
                blocks.push((*category, block));
            }
        }
        let workers = std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .min(total_blocks)
            .max(1);
        let mut keys = vec![[0u8; DEDUP_KEY_BYTES]; total_blocks];
        let per_worker = total_blocks.div_ceil(workers);
        std::thread::scope(|scope| {
            for (chunk, slots) in keys.chunks_mut(per_worker).enumerate() {
                let first = chunk * per_worker;
                let blocks = &blocks;
                scope.spawn(move || {
                    for (offset, slot) in slots.iter_mut().enumerate() {
                        let (_, data) = blocks[first + offset];
                        *slot = DedupBlock::new(data).key();
                    }
                });
            }
        });
        let mut fresh = HashSet::new();
        let mut unique = Vec::new();
        for (index, key) in keys.iter().copied().enumerate() {
            let (_, data) = blocks[index];
            if self.dedup_seen.contains(&key) || !fresh.insert(key) {
                self.stats.account_dedup_reference(data.len() as u64, true);
            } else {
                unique.push((index, key));
            }
        }
        let encoded = encode_unique_dedup_blocks(&blocks, &unique)?;
        for unit in encoded {
            self.append_encoded(unit)?;
        }
        let mut result = Vec::with_capacity(entries.len());
        let mut cursor = 0usize;
        for count in counts {
            result.push(keys[cursor..cursor + count].to_vec());
            cursor += count;
        }
        Ok(result)
    }

    pub fn encode_dedup_block(category: Category, block: DedupBlock<'_>) -> Result<Encoded, Error> {
        let DedupBlock { data, key } = block;
        let raw = DEDUP_KEY_BYTES.saturating_add(data.len());
        if raw > MAX_FRAGMENT_BYTES {
            return Err(Error::ChunkTooLarge {
                id: crate::chunk::ids::DEDUP_BLOCK,
                size: raw as u64,
            });
        }
        let raw_len = u32::try_from(raw).map_err(|_| Error::ChunkTooLarge {
            id: crate::chunk::ids::DEDUP_BLOCK,
            size: raw as u64,
        })?;
        let payload = if data.len() >= category.policy().threshold {
            policy::compress(category, data)?
        } else {
            None
        };
        let stored_data_len = payload.as_ref().map_or(data.len(), Vec::len);
        let stored_len = DEDUP_KEY_BYTES
            .checked_add(stored_data_len)
            .and_then(|stored| u32::try_from(stored).ok())
            .ok_or(Error::ChunkTooLarge {
                id: crate::chunk::ids::DEDUP_BLOCK,
                size: stored_data_len as u64,
            })?;
        if u64::from(stored_len) > MAX_CHUNK_BYTES {
            return Err(Error::ChunkTooLarge {
                id: crate::chunk::ids::DEDUP_BLOCK,
                size: u64::from(stored_len),
            });
        }
        let mut hasher = Xxh3::new();
        hasher.update(&key);
        hasher.update(data);
        let mut bytes = Vec::with_capacity(CHUNK_HEADER_LEN + stored_len as usize);
        bytes.extend_from_slice(&chunk_header(
            crate::chunk::ids::DEDUP_BLOCK,
            category,
            0,
            false,
            false,
            raw_len,
            hasher.digest(),
            stored_len,
            payload.is_some(),
        ));
        bytes.extend_from_slice(&key);
        match &payload {
            Some(stored) => bytes.extend_from_slice(stored),
            None => bytes.extend_from_slice(data),
        }
        Ok(Encoded {
            bytes,
            category,
            raw: u64::from(raw_len),
            stored: u64::from(stored_len),
            compressed: payload.is_some(),
            dedup_key: Some(key),
        })
    }

    pub fn append_encoded(&mut self, encoded: Encoded) -> Result<(), Error> {
        let dedup = encoded.dedup_key.map(|key| (key, self.len()));
        let reused = encoded
            .dedup_key
            .is_some_and(|key| self.dedup_seen.contains(&key));
        self.append(&encoded.bytes)?;
        if let Some((key, offset)) = dedup {
            self.register_dedup(key, offset);
            self.stats.account_dedup(
                encoded.raw.saturating_sub(DEDUP_KEY_BYTES as u64),
                encoded.stored.saturating_sub(DEDUP_KEY_BYTES as u64),
            );
            self.stats.account_dedup_reference(
                encoded.raw.saturating_sub(DEDUP_KEY_BYTES as u64),
                reused,
            );
        }
        self.chunks = self
            .chunks
            .checked_add(1)
            .ok_or(Error::TooManyChunks(self.chunks))?;
        self.stats.account(
            encoded.category,
            encoded.raw,
            encoded.stored,
            encoded.compressed,
        );
        Ok(())
    }

    pub fn append_verbatim(
        &mut self,
        chunk: &crate::raw::RawChunk,
        bytes: &[u8],
    ) -> Result<(), Error> {
        if bytes.len() as u64 != CHUNK_HEADER_LEN as u64 + u64::from(chunk.stored_len) {
            return Err(Error::ChunkTooLarge {
                id: chunk.id,
                size: bytes.len() as u64,
            });
        }
        if chunk.id == crate::chunk::ids::DEDUP_BLOCK {
            if chunk.stored_len < DEDUP_KEY_BYTES as u32 || chunk.raw_len < DEDUP_KEY_BYTES as u32 {
                return Err(Error::DedupIndex(
                    "a dedup block payload is shorter than its key",
                ));
            }
            let start = CHUNK_HEADER_LEN;
            let key: [u8; DEDUP_KEY_BYTES] = bytes[start..start + DEDUP_KEY_BYTES]
                .try_into()
                .expect("godray dedup key length is fixed");
            let offset = self.len();
            self.append(bytes)?;
            self.register_dedup(key, offset);
        } else {
            self.append(bytes)?;
        }
        self.chunks = self
            .chunks
            .checked_add(1)
            .ok_or(Error::TooManyChunks(self.chunks))?;
        self.stats.account(
            chunk.category,
            u64::from(chunk.raw_len),
            u64::from(chunk.stored_len),
            chunk.compressed,
        );
        Ok(())
    }

    pub fn push_batch(&mut self, batch: &[Vec<Record>]) -> Result<(), Error> {
        let mut pieces = Vec::new();
        let mut bytes = 0usize;
        for unit in batch {
            for record in unit {
                let payload = record.payload.as_slice();
                if payload.len() as u64 > MAX_RECORD_BYTES {
                    return Err(Error::RecordTooLarge {
                        id: record.id,
                        size: payload.len() as u64,
                        limit: MAX_RECORD_BYTES,
                    });
                }
                if payload.len() <= STREAM_FRAGMENT_BYTES {
                    pieces.push(Piece {
                        id: record.id,
                        category: record.category,
                        part: 0,
                        last: false,
                        fragmented: false,
                        payload,
                    });
                    bytes = bytes.saturating_add(payload.len());
                    if bytes >= STREAM_BATCH_BYTES {
                        self.push_pieces(&pieces)?;
                        pieces.clear();
                        bytes = 0;
                    }
                    continue;
                }
                let mut start = 0usize;
                let mut part = 0u16;
                while start < payload.len() {
                    let end = (start + STREAM_FRAGMENT_BYTES).min(payload.len());
                    pieces.push(Piece {
                        id: record.id,
                        category: record.category,
                        part,
                        last: end == payload.len(),
                        fragmented: true,
                        payload: &payload[start..end],
                    });
                    bytes = bytes.saturating_add(end - start);
                    part = part.checked_add(1).ok_or(Error::RecordTooLarge {
                        id: record.id,
                        size: payload.len() as u64,
                        limit: MAX_RECORD_BYTES,
                    })?;
                    start = end;
                }
                if bytes >= STREAM_BATCH_BYTES {
                    self.push_pieces(&pieces)?;
                    pieces.clear();
                    bytes = 0;
                }
            }
        }
        if !pieces.is_empty() {
            self.push_pieces(&pieces)?;
        }
        Ok(())
    }

    pub fn merge(&mut self, mut other: Self) -> Result<(), Error> {
        self.ensure_healthy()?;
        if other.faulted {
            self.faulted = true;
            return Err(Error::StreamFaulted);
        }
        if other.chunks == 0 {
            return Ok(());
        }
        self.transfer_charge(&mut other)?;
        let base = self.len();
        let chunks = self
            .chunks
            .checked_add(other.chunks)
            .ok_or(Error::TooManyChunks(self.chunks))?;
        if self.chunks == 0 {
            self.parts = std::mem::take(&mut other.parts);
            self.open = std::mem::take(&mut other.open);
            self.dedup_entries = std::mem::take(&mut other.dedup_entries);
            self.dedup_seen = std::mem::take(&mut other.dedup_seen);
        } else {
            self.seal_open();
            self.parts.append(&mut other.parts);
            if !other.open.is_empty() {
                self.open.extend_from_slice(&other.open);
                self.spill_open()?;
            }
            for (key, offset) in std::mem::take(&mut other.dedup_entries) {
                if self.dedup_seen.insert(key) {
                    self.dedup_entries.push((key, base + offset));
                }
            }
        }
        self.chunks = chunks;
        self.stats.merge(&other.stats);
        Ok(())
    }

    pub fn write_to<W: Write>(&self, sink: &mut W, hasher: &mut Xxh3) -> Result<(), Error> {
        self.ensure_healthy()?;
        for part in &self.parts {
            part.write_to(sink, hasher)?;
        }
        if !self.open.is_empty() {
            sink.write_all(&self.open)?;
            hasher.update(&self.open);
        }
        Ok(())
    }

    pub fn write_to_unhashed<W: Write>(&self, sink: &mut W) -> Result<(), Error> {
        self.ensure_healthy()?;
        for part in &self.parts {
            part.write_to_unhashed(sink)?;
        }
        sink.write_all(&self.open)?;
        Ok(())
    }

    pub fn write_to_releasing<W: Write>(
        mut self,
        sink: &mut W,
        hasher: &mut Xxh3,
    ) -> Result<(), Error> {
        self.ensure_healthy()?;
        for part in std::mem::take(&mut self.parts) {
            let len = match &part {
                Part::File { len, .. } => Some(*len),
                Part::Bytes(_) => None,
            };
            part.write_to(sink, hasher)?;
            drop(part);
            if let Some(len) = len {
                self.refund(len);
            }
        }
        if !self.open.is_empty() {
            sink.write_all(&self.open)?;
            hasher.update(&self.open);
        }
        Ok(())
    }

    fn push_pieces(&mut self, pieces: &[Piece<'_>]) -> Result<(), Error> {
        for encoded in encode_pieces(pieces)? {
            self.append_encoded(encoded)?;
        }
        Ok(())
    }

    fn seal_open(&mut self) {
        if !self.open.is_empty() {
            self.parts.push(Part::Bytes(std::mem::take(&mut self.open)));
        }
    }

    fn spill_open(&mut self) -> Result<(), Error> {
        if self.open.len() < SPOOL_THRESHOLD_BYTES {
            return Ok(());
        }
        self.ensure_healthy()?;
        let open = std::mem::take(&mut self.open);
        match self.spill_bytes(&open) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.open = open;
                Err(error)
            }
        }
    }

    fn spill_bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        for block in bytes.chunks(SPOOL_PART_BYTES) {
            let len = block.len() as u64;
            self.charge(len)?;
            let path = self.target.reserve();
            let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => file,
                Err(error) => {
                    self.refund(len);
                    return Err(self.fault(error.into()));
                }
            };
            if let Err(error) = file.write_all(block) {
                drop(file);
                let _ = std::fs::remove_file(&path);
                self.refund(len);
                return Err(self.fault(error.into()));
            }
            self.parts.push(Part::File { path, len });
        }
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.ensure_healthy()?;
        if self.open.is_empty() && bytes.len() >= SPOOL_THRESHOLD_BYTES {
            return self.spill_bytes(bytes);
        }
        let original = self.open.len();
        self.open.extend_from_slice(bytes);
        if let Err(error) = self.spill_open() {
            self.open.truncate(original);
            return Err(error);
        }
        Ok(())
    }
}

impl Drop for ChunkSpool {
    fn drop(&mut self) {
        self.parts.clear();
        self.release_all();
    }
}

fn encode_unique_dedup_blocks(
    blocks: &[(Category, &[u8])],
    unique: &[(usize, [u8; DEDUP_KEY_BYTES])],
) -> Result<Vec<Encoded>, Error> {
    if unique.len() <= 1 {
        return unique
            .iter()
            .map(|(index, key)| {
                let (category, data) = blocks[*index];
                ChunkSpool::encode_dedup_block(category, DedupBlock { data, key: *key })
            })
            .collect();
    }
    let workers = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .min(unique.len())
        .max(1);
    let ranges = plan_ranges_unique(unique.len(), workers);
    let mut encoded = Vec::with_capacity(unique.len());
    std::thread::scope(|scope| -> Result<(), Error> {
        let mut handles = Vec::with_capacity(ranges.len());
        for (start, end) in ranges {
            let slice = &unique[start..end];
            handles.push(scope.spawn(move || {
                slice
                    .iter()
                    .map(|(index, key)| {
                        let (category, data) = blocks[*index];
                        ChunkSpool::encode_dedup_block(category, DedupBlock { data, key: *key })
                    })
                    .collect::<Result<Vec<_>, Error>>()
            }));
        }
        for handle in handles {
            let part = handle.join().map_err(|_| {
                Error::Io(std::io::Error::other("dedup compression worker panicked"))
            })??;
            encoded.extend(part);
        }
        Ok(())
    })?;
    Ok(encoded)
}

fn plan_ranges_unique(items: usize, workers: usize) -> Vec<(usize, usize)> {
    if items == 0 || workers == 0 {
        return Vec::new();
    }
    let workers = workers.min(items);
    let mut ranges = Vec::with_capacity(workers);
    let mut start = 0;
    for index in 0..workers {
        let remaining = items - start;
        let remaining_workers = workers - index;
        let take = remaining.div_ceil(remaining_workers);
        ranges.push((start, start + take));
        start += take;
    }
    ranges
}

fn encode_pieces(pieces: &[Piece<'_>]) -> Result<Vec<Encoded>, Error> {
    let sizes: Vec<usize> = pieces.iter().map(|piece| piece.payload.len()).collect();
    let total: usize = sizes.iter().sum();
    let workers = if total < PARALLEL_THRESHOLD_BYTES {
        1
    } else {
        std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .min(pieces.len())
            .max(1)
    };
    if workers <= 1 {
        return pieces.iter().map(encode_piece).collect();
    }
    let ranges = plan_ranges(&sizes, workers);
    let mut encoded = Vec::with_capacity(pieces.len());
    std::thread::scope(|scope| -> Result<(), Error> {
        let mut handles = Vec::with_capacity(ranges.len());
        for (start, end) in &ranges {
            let slice = &pieces[*start..*end];
            handles.push(scope.spawn(move || {
                slice
                    .iter()
                    .map(encode_piece)
                    .collect::<Result<Vec<_>, Error>>()
            }));
        }
        for handle in handles {
            let part = handle.join().map_err(|_| {
                Error::Io(std::io::Error::other("chunk compression worker panicked"))
            })??;
            encoded.extend(part);
        }
        Ok(())
    })?;
    Ok(encoded)
}

fn encode_piece(piece: &Piece<'_>) -> Result<Encoded, Error> {
    if piece.id == crate::chunk::ids::DEDUP_BLOCK {
        return encode_dedup_piece(piece);
    }
    let raw_len = u32::try_from(piece.payload.len()).map_err(|_| Error::ChunkTooLarge {
        id: piece.id,
        size: piece.payload.len() as u64,
    })?;
    let compressed = policy::compress(piece.category, piece.payload)?;
    let (compressed_flag, stored) = match &compressed {
        Some(data) => (FLAG_COMPRESSED, data.as_slice()),
        None => (0, piece.payload),
    };
    if stored.len() as u64 > MAX_CHUNK_BYTES {
        return Err(Error::ChunkTooLarge {
            id: piece.id,
            size: stored.len() as u64,
        });
    }
    let stored_len = u32::try_from(stored.len()).map_err(|_| Error::ChunkTooLarge {
        id: piece.id,
        size: stored.len() as u64,
    })?;
    let bytes = chunk_record(
        piece.id,
        piece.category,
        piece.part,
        piece.last,
        piece.fragmented,
        raw_len,
        xxhash_rust::xxh3::xxh3_64(piece.payload),
        stored_len,
        stored,
        compressed_flag != 0,
    );
    Ok(Encoded {
        bytes,
        category: piece.category,
        raw: u64::from(raw_len),
        stored: u64::from(stored_len),
        compressed: compressed.is_some(),
        dedup_key: match piece.id == crate::chunk::ids::DEDUP_BLOCK {
            true => Some(dedup_key_of(piece.payload)?),
            false => None,
        },
    })
}

fn encode_dedup_piece(piece: &Piece<'_>) -> Result<Encoded, Error> {
    if piece.fragmented {
        return Err(Error::DedupIndex("a dedup block cannot be fragmented"));
    }
    let key = dedup_key_of(piece.payload)?;
    let data = &piece.payload[16..];
    let raw_len = u32::try_from(piece.payload.len()).map_err(|_| Error::ChunkTooLarge {
        id: piece.id,
        size: piece.payload.len() as u64,
    })?;
    let compressed = policy::compress(piece.category, data)?;
    let stored = compressed.as_ref().map_or(data, Vec::as_slice);
    let stored_len = u32::try_from(16 + stored.len()).map_err(|_| Error::ChunkTooLarge {
        id: piece.id,
        size: stored.len() as u64,
    })?;
    if u64::from(stored_len) > MAX_CHUNK_BYTES {
        return Err(Error::ChunkTooLarge {
            id: piece.id,
            size: u64::from(stored_len),
        });
    }
    let mut bytes = Vec::with_capacity(CHUNK_HEADER_LEN + 16 + stored.len());
    bytes.extend_from_slice(&chunk_header(
        piece.id,
        piece.category,
        piece.part,
        piece.last,
        piece.fragmented,
        raw_len,
        xxhash_rust::xxh3::xxh3_64(piece.payload),
        stored_len,
        compressed.is_some(),
    ));
    bytes.extend_from_slice(&key);
    bytes.extend_from_slice(stored);
    Ok(Encoded {
        bytes,
        category: piece.category,
        raw: u64::from(raw_len),
        stored: u64::from(stored_len),
        compressed: compressed.is_some(),
        dedup_key: Some(key),
    })
}

fn dedup_key_of(payload: &[u8]) -> Result<[u8; 16], Error> {
    let key: [u8; 16] = payload
        .get(..16)
        .ok_or(Error::DedupIndex(
            "a dedup block payload is shorter than its key",
        ))?
        .try_into()
        .expect("godray dedup key length is fixed");
    if xxhash_rust::xxh3::xxh3_128(&payload[16..]).to_le_bytes() != key {
        return Err(Error::DedupIndex(
            "a dedup block payload does not match its key",
        ));
    }
    Ok(key)
}

pub(crate) fn chunk_header(
    id: ChunkId,
    category: Category,
    part: u16,
    last: bool,
    fragmented: bool,
    raw_len: u32,
    checksum: u64,
    stored_len: u32,
    compressed: bool,
) -> [u8; CHUNK_HEADER_LEN] {
    let flags = if compressed { FLAG_COMPRESSED } else { 0 }
        | if fragmented { FLAG_FRAGMENT } else { 0 }
        | (category.code() << CATEGORY_SHIFT);
    let mut bytes = [0u8; CHUNK_HEADER_LEN];
    bytes[0..4].copy_from_slice(&id.raw().to_le_bytes());
    bytes[4] = flags;
    bytes[5..7].copy_from_slice(&part.to_le_bytes());
    bytes[7] = u8::from(last);
    bytes[8..12].copy_from_slice(&stored_len.to_le_bytes());
    bytes[12..16].copy_from_slice(&raw_len.to_le_bytes());
    bytes[16..24].copy_from_slice(&checksum.to_le_bytes());
    bytes
}

fn chunk_record(
    id: ChunkId,
    category: Category,
    part: u16,
    last: bool,
    fragmented: bool,
    raw_len: u32,
    checksum: u64,
    stored_len: u32,
    stored: &[u8],
    compressed: bool,
) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(CHUNK_HEADER_LEN + stored.len());
    bytes.extend_from_slice(&chunk_header(
        id, category, part, last, fragmented, raw_len, checksum, stored_len, compressed,
    ));
    bytes.extend_from_slice(stored);
    bytes
}

fn plan_ranges(sizes: &[usize], workers: usize) -> Vec<(usize, usize)> {
    let total: usize = sizes.iter().sum();
    let target = total.div_ceil(workers).max(1);
    let mut ranges = Vec::with_capacity(workers);
    let mut start = 0usize;
    let mut weight = 0usize;
    for (index, size) in sizes.iter().enumerate() {
        if weight >= target && ranges.len() + 1 < workers {
            ranges.push((start, index));
            start = index;
            weight = 0;
        }
        weight = weight.saturating_add(*size);
    }
    ranges.push((start, sizes.len()));
    ranges
}
