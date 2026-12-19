use crate::chunk::ChunkId;
use crate::policy::Category;

pub const CHUNK_HEADER_LEN: usize = 24;
pub const FLAG_COMPRESSED: u8 = 1 << 0;
pub const FLAG_FRAGMENT: u8 = 1 << 1;
pub const CATEGORY_SHIFT: u32 = 2;
pub const CATEGORY_MASK: u8 = 0b11 << CATEGORY_SHIFT;
pub const KNOWN_FLAGS: u8 = FLAG_COMPRESSED | FLAG_FRAGMENT | CATEGORY_MASK;
pub const MAX_FRAGMENT_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct StreamStats {
    pub chunks: u32,
    pub raw_bytes: u64,
    pub stored_bytes: u64,
    pub compressed_chunks: u64,
    pub command_chunks: u64,
    pub geometry_chunks: u64,
    pub texture_chunks: u64,
    pub metadata_chunks: u64,
    pub dedup_blocks: u64,
    pub dedup_raw_bytes: u64,
    pub dedup_stored_bytes: u64,
    pub dedup_references: u64,
    pub dedup_reused_blocks: u64,
    pub dedup_reused_bytes: u64,
}

impl StreamStats {
    pub fn account(&mut self, category: Category, raw: u64, stored: u64, compressed: bool) {
        self.chunks = self.chunks.saturating_add(1);
        self.raw_bytes = self.raw_bytes.saturating_add(raw);
        self.stored_bytes = self.stored_bytes.saturating_add(stored);
        if compressed {
            self.compressed_chunks = self.compressed_chunks.saturating_add(1);
        }
        let counter = match category {
            Category::Command => &mut self.command_chunks,
            Category::Geometry => &mut self.geometry_chunks,
            Category::Texture => &mut self.texture_chunks,
            Category::Metadata => &mut self.metadata_chunks,
        };
        *counter = counter.saturating_add(1);
    }

    pub fn account_dedup(&mut self, raw: u64, stored: u64) {
        self.dedup_blocks = self.dedup_blocks.saturating_add(1);
        self.dedup_raw_bytes = self.dedup_raw_bytes.saturating_add(raw);
        self.dedup_stored_bytes = self.dedup_stored_bytes.saturating_add(stored);
    }

    pub fn account_dedup_reference(&mut self, bytes: u64, reused: bool) {
        self.dedup_references = self.dedup_references.saturating_add(1);
        if reused {
            self.dedup_reused_blocks = self.dedup_reused_blocks.saturating_add(1);
            self.dedup_reused_bytes = self.dedup_reused_bytes.saturating_add(bytes);
        }
    }

    pub fn dedup_saved_bytes(&self, content_bytes: u64) -> u64 {
        if self.dedup_references > 0 {
            return self.dedup_reused_bytes;
        }
        if self.dedup_blocks == 0 {
            return 0;
        }
        content_bytes.saturating_sub(self.dedup_raw_bytes)
    }

    pub fn dedup_summary(&self, content_bytes: u64) -> String {
        format!(
            "blocks={} references={} reusedBlocks={} rawBytes={} storedBytes={} savedBytes={}",
            self.dedup_blocks,
            self.dedup_references,
            self.dedup_reused_blocks,
            self.dedup_raw_bytes,
            self.dedup_stored_bytes,
            self.dedup_saved_bytes(content_bytes)
        )
    }

    pub fn merge(&mut self, other: &Self) {
        self.chunks = self.chunks.saturating_add(other.chunks);
        self.raw_bytes = self.raw_bytes.saturating_add(other.raw_bytes);
        self.stored_bytes = self.stored_bytes.saturating_add(other.stored_bytes);
        self.compressed_chunks = self
            .compressed_chunks
            .saturating_add(other.compressed_chunks);
        self.command_chunks = self.command_chunks.saturating_add(other.command_chunks);
        self.geometry_chunks = self.geometry_chunks.saturating_add(other.geometry_chunks);
        self.texture_chunks = self.texture_chunks.saturating_add(other.texture_chunks);
        self.metadata_chunks = self.metadata_chunks.saturating_add(other.metadata_chunks);
        self.dedup_blocks = self.dedup_blocks.saturating_add(other.dedup_blocks);
        self.dedup_raw_bytes = self.dedup_raw_bytes.saturating_add(other.dedup_raw_bytes);
        self.dedup_stored_bytes = self
            .dedup_stored_bytes
            .saturating_add(other.dedup_stored_bytes);
        self.dedup_references = self.dedup_references.saturating_add(other.dedup_references);
        self.dedup_reused_blocks = self
            .dedup_reused_blocks
            .saturating_add(other.dedup_reused_blocks);
        self.dedup_reused_bytes = self
            .dedup_reused_bytes
            .saturating_add(other.dedup_reused_bytes);
    }
}

pub struct Record {
    pub id: ChunkId,
    pub category: Category,
    pub payload: Vec<u8>,
}

impl Record {
    pub fn new(id: ChunkId, category: Category, payload: Vec<u8>) -> Self {
        Self {
            id,
            category,
            payload,
        }
    }
}
