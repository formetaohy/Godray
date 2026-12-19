use lampas_core::binary::{Error as BinaryError, Reader, Writer};

use crate::error::Error;
use crate::policy::Category;
use crate::reader::CaptureReader;
use crate::spool::{ChunkSpool, DedupBlock};

pub const DEDUP_BLOCK_BYTES: u64 = 64 << 10;
pub const DEDUP_KEY_BYTES: usize = 16;

pub fn push_dedup_content(
    spool: &mut ChunkSpool,
    category: Category,
    data: &[u8],
) -> Result<Vec<[u8; DEDUP_KEY_BYTES]>, Error> {
    let mut keys = Vec::with_capacity(data.len().div_ceil(DEDUP_BLOCK_BYTES as usize));
    for block in data.chunks(DEDUP_BLOCK_BYTES as usize) {
        let dedup = DedupBlock::new(block);
        let key = dedup.key();
        spool.push_dedup_block_unique(category, dedup)?;
        keys.push(key);
    }
    Ok(keys)
}

pub fn encode_keys(
    writer: &mut Writer,
    data_len: u64,
    keys: &[[u8; DEDUP_KEY_BYTES]],
) -> Result<(), BinaryError> {
    let expected = data_len.div_ceil(DEDUP_BLOCK_BYTES);
    if keys.len() as u64 != expected {
        return Err(BinaryError::LengthOverflow(keys.len()));
    }
    writer.count(keys.len())?;
    for key in keys {
        writer.bytes(key);
    }
    Ok(())
}

pub fn decode_keys(
    reader: &mut Reader<'_>,
    data_len: u64,
) -> Result<Vec<[u8; DEDUP_KEY_BYTES]>, BinaryError> {
    let count = reader.count()?;
    let expected = data_len.div_ceil(DEDUP_BLOCK_BYTES);
    if count as u64 != expected {
        return Err(BinaryError::LengthOverflow(count));
    }
    let mut keys = Vec::with_capacity(count);
    for _ in 0..count {
        let bytes = reader.slice(DEDUP_KEY_BYTES)?;
        keys.push(bytes.try_into().expect("lampas dedup key length is fixed"));
    }
    Ok(keys)
}

pub fn resolve_dedup_content(
    reader: &mut CaptureReader,
    data_len: u64,
    keys: &[[u8; DEDUP_KEY_BYTES]],
) -> Result<Vec<u8>, Error> {
    let expected_keys = data_len.div_ceil(DEDUP_BLOCK_BYTES);
    if keys.len() as u64 != expected_keys {
        return Err(Error::DedupIndex(
            "content block count does not match its length",
        ));
    }
    let size = usize::try_from(data_len)
        .map_err(|_| Error::DedupIndex("content length exceeds this host"))?;
    let mut data = Vec::with_capacity(size);
    let mut written = 0u64;
    for key in keys {
        let block = reader.read_block(key)?;
        let expect = (data_len - written).min(DEDUP_BLOCK_BYTES);
        if block.len() as u64 != expect {
            return Err(Error::DedupIndex(
                "dedup block length does not match its content run",
            ));
        }
        data.extend_from_slice(&block);
        written += expect;
    }
    if written != data_len {
        return Err(Error::DedupIndex("dedup content length does not match"));
    }
    Ok(data)
}
