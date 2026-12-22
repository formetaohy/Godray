pub const OVERDRAW_LOG_HEADER_BYTES: u64 = 8;
pub const OVERDRAW_LOG_RECORD_BYTES: u64 = 8;
pub const OVERDRAW_LOG_BUDGET_BYTES: u64 = 512 * 1024 * 1024;
pub const OVERDRAW_LOG_DENSE_PIXELS: u64 = 4 * 1024 * 1024;
pub const OVERDRAW_LOG_DECODE_BUDGET: u64 = 256 * 1024 * 1024;

pub fn overdraw_log_capacity() -> u32 {
    ((OVERDRAW_LOG_BUDGET_BYTES - OVERDRAW_LOG_HEADER_BYTES) / OVERDRAW_LOG_RECORD_BYTES) as u32
}

pub fn overdraw_log_buffer_bytes(capacity: u32) -> Option<u64> {
    if capacity == 0 {
        return None;
    }
    let records = u64::from(capacity).checked_mul(OVERDRAW_LOG_RECORD_BYTES)?;
    OVERDRAW_LOG_HEADER_BYTES.checked_add(records)
}
