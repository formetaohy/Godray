mod append;
pub mod chunk;
pub mod content;
pub mod cursor;
mod digest;
pub mod error;
pub mod header;
pub mod live;
pub mod policy;
pub mod raw;
pub mod reader;
pub mod section;
pub mod spool;
pub mod stream;
pub mod tail;
pub mod validate;
pub mod writer;

pub use append::{append_record, append_records};
pub use chunk::{ChunkId, END_PAYLOAD_LEN, MAX_CHUNK_BYTES, chunk_id, ids};
pub use cursor::RecordCursor;
pub use error::Error;
pub use header::{BASE_HEADER_LEN, FormatVersion, HEADER_LEN, Header, MAGIC};
pub use live::{ContentStream, LiveWriter};
pub use policy::{Category, Policy};
pub use raw::{RawChunk, RawFile};
pub use reader::{CaptureReader, Chunk, ContentLocation, ContentSink, Verification};
pub use section::{SectionDirectory, SectionEntry, SectionKind};
pub use spool::{ChunkSpool, DedupBlock, Encoded, SpoolTarget};
pub use stream::{
    CHUNK_HEADER_LEN, FLAG_COMPRESSED, FLAG_FRAGMENT, MAX_RECORD_BYTES, Record, StreamStats,
};
pub use tail::{TailCursor, TailStatus};
pub use validate::CaptureStats;
pub use writer::{
    CAPTURE_MAX_BYTES_ENV, OwnedSection, Section, Written, write, write_owned, write_owned_limited,
    write_owned_limited_version,
};
