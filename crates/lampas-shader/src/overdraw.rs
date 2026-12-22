use crate::error::{Error, Result};

pub const MAX_PIXELS: u64 = 1 << 28;
pub const LOG_HEADER_BYTES: u64 = 8;
pub const LOG_RECORD_BYTES: u64 = 8;
pub const LOG_BUDGET_BYTES: u64 = 512 * 1024 * 1024;

pub fn log_capacity() -> u32 {
    ((LOG_BUDGET_BYTES - LOG_HEADER_BYTES) / LOG_RECORD_BYTES) as u32
}

pub fn log_buffer_bytes(capacity: u32) -> Result<u64> {
    if capacity == 0 {
        return Err(Error::OverdrawBuffer {
            bytes: 0,
            needed: LOG_HEADER_BYTES as usize + LOG_RECORD_BYTES as usize,
        });
    }
    let records =
        u64::from(capacity)
            .checked_mul(LOG_RECORD_BYTES)
            .ok_or(Error::OverdrawBuffer {
                bytes: 0,
                needed: usize::MAX,
            })?;
    LOG_HEADER_BYTES
        .checked_add(records)
        .ok_or(Error::OverdrawBuffer {
            bytes: 0,
            needed: usize::MAX,
        })
}

pub fn buffer_bytes(width: u32, height: u32) -> Result<u64> {
    if width == 0 || height == 0 {
        return Err(Error::OverdrawBuffer {
            bytes: 0,
            needed: u64::from(width.max(1)).saturating_mul(u64::from(height.max(1))) as usize,
        });
    }
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .filter(|pixels| *pixels <= MAX_PIXELS)
        .ok_or(Error::OverdrawBuffer {
            bytes: 0,
            needed: usize::MAX,
        })?;
    pixels.checked_mul(4).ok_or(Error::OverdrawBuffer {
        bytes: 0,
        needed: usize::MAX,
    })
}

pub fn decode(width: u32, height: u32, bytes: &[u8]) -> Result<Vec<u32>> {
    let needed =
        usize::try_from(buffer_bytes(width, height)?).map_err(|_| Error::OverdrawBuffer {
            bytes: bytes.len(),
            needed: usize::MAX,
        })?;
    if bytes.len() < needed {
        return Err(Error::OverdrawBuffer {
            bytes: bytes.len(),
            needed,
        });
    }
    Ok(bytes[..needed]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect())
}
