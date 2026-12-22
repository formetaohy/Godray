use std::collections::HashMap;

use lampas_core::overdraw::{
    OVERDRAW_LOG_DECODE_BUDGET, OVERDRAW_LOG_DENSE_PIXELS, OVERDRAW_LOG_HEADER_BYTES,
    OVERDRAW_LOG_RECORD_BYTES,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverdrawCoverage {
    pub width: u32,
    pub height: u32,
    pub counts: Vec<u32>,
}

impl OverdrawCoverage {
    pub fn new(width: u32, height: u32, counts: Vec<u32>) -> Self {
        Self {
            width,
            height,
            counts,
        }
    }

    pub fn total_fragments(&self) -> u64 {
        self.counts.iter().map(|count| u64::from(*count)).sum()
    }

    pub fn covered_pixels(&self) -> u32 {
        self.counts.iter().filter(|count| **count > 0).count() as u32
    }

    pub fn max_overdraw(&self) -> u32 {
        self.counts.iter().copied().max().unwrap_or(0)
    }

    pub fn average_overdraw(&self) -> f64 {
        let covered = self.covered_pixels();
        if covered == 0 {
            0.0
        } else {
            self.total_fragments() as f64 / f64::from(covered)
        }
    }

    pub fn average_overdraw_all_pixels(&self) -> f64 {
        let pixels = self.counts.len();
        if pixels == 0 {
            0.0
        } else {
            self.total_fragments() as f64 / pixels as f64
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverdrawSparse {
    pub width: u32,
    pub height: u32,
    pub counts: Vec<(u32, u32)>,
}

impl OverdrawSparse {
    pub fn new(width: u32, height: u32, counts: Vec<(u32, u32)>) -> Self {
        Self {
            width,
            height,
            counts: counts.into_iter().filter(|(_, count)| *count > 0).collect(),
        }
    }

    pub fn total_fragments(&self) -> u64 {
        self.counts.iter().map(|(_, count)| u64::from(*count)).sum()
    }

    pub fn covered_pixels(&self) -> u32 {
        self.counts.len() as u32
    }

    pub fn max_overdraw(&self) -> u32 {
        self.counts
            .iter()
            .map(|(_, count)| *count)
            .max()
            .unwrap_or(0)
    }

    pub fn average_overdraw(&self) -> f64 {
        let covered = self.covered_pixels();
        if covered == 0 {
            0.0
        } else {
            self.total_fragments() as f64 / f64::from(covered)
        }
    }

    pub fn to_coverage(&self) -> OverdrawCoverage {
        let mut counts = vec![0u32; self.width as usize * self.height as usize];
        for (pixel, count) in &self.counts {
            if let Some(slot) = counts.get_mut(*pixel as usize) {
                *slot = *count;
            }
        }
        OverdrawCoverage::new(self.width, self.height, counts)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverdrawSamples {
    Dense(OverdrawCoverage),
    Sparse(OverdrawSparse),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverdrawLogEvent {
    pub tag: u32,
    pub width: u32,
    pub height: u32,
}

enum LogBucket {
    Dense(Vec<u32>),
    Sparse(HashMap<u32, u32>),
}

pub fn decode_overdraw_log(
    bytes: &[u8],
    capacity: u32,
    events: &[OverdrawLogEvent],
) -> Result<Vec<OverdrawSamples>, String> {
    if bytes.len() < OVERDRAW_LOG_HEADER_BYTES as usize {
        return Err("overdraw log output is shorter than its header".to_owned());
    }
    let count = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if count > capacity {
        return Err("overdraw log overflowed its fragment budget".to_owned());
    }
    let count = count as usize;
    let length = (OVERDRAW_LOG_HEADER_BYTES as usize)
        .checked_add(
            count
                .checked_mul(OVERDRAW_LOG_RECORD_BYTES as usize)
                .ok_or_else(|| "overdraw log size overflows".to_owned())?,
        )
        .ok_or_else(|| "overdraw log size overflows".to_owned())?;
    let records = bytes
        .get(OVERDRAW_LOG_HEADER_BYTES as usize..length)
        .ok_or_else(|| "overdraw log output is truncated".to_owned())?;
    let mut tags = HashMap::with_capacity(events.len());
    let mut buckets = Vec::with_capacity(events.len());
    for (index, event) in events.iter().enumerate() {
        if tags.insert(event.tag, index).is_some() {
            return Err("overdraw log event tags are not unique".to_owned());
        }
        let pixels = u64::from(event.width) * u64::from(event.height);
        if pixels <= OVERDRAW_LOG_DENSE_PIXELS {
            buckets.push(LogBucket::Dense(vec![0u32; pixels as usize]));
        } else {
            buckets.push(LogBucket::Sparse(HashMap::new()));
        }
    }
    for record in records
        .as_chunks::<{ OVERDRAW_LOG_RECORD_BYTES as usize }>()
        .0
    {
        let pixel = u32::from_le_bytes([record[0], record[1], record[2], record[3]]);
        let tag = u32::from_le_bytes([record[4], record[5], record[6], record[7]]);
        let Some(&index) = tags.get(&tag) else {
            return Err("overdraw log event tag is out of range".to_owned());
        };
        let event = &events[index];
        if u64::from(pixel) >= u64::from(event.width) * u64::from(event.height) {
            return Err("overdraw log pixel index is out of range".to_owned());
        }
        match &mut buckets[index] {
            LogBucket::Dense(counts) => {
                counts[pixel as usize] = counts[pixel as usize].saturating_add(1);
            }
            LogBucket::Sparse(counts) => {
                let total = counts.entry(pixel).or_insert(0);
                *total = total.saturating_add(1);
            }
        }
    }
    let mut results = Vec::with_capacity(events.len());
    for (bucket, event) in buckets.into_iter().zip(events.iter()) {
        match bucket {
            LogBucket::Dense(counts) => results.push(OverdrawSamples::Dense(
                OverdrawCoverage::new(event.width, event.height, counts),
            )),
            LogBucket::Sparse(counts) => {
                let mut counts: Vec<(u32, u32)> = counts.into_iter().collect();
                counts.sort_unstable_by_key(|entry| entry.0);
                results.push(OverdrawSamples::Sparse(OverdrawSparse::new(
                    event.width,
                    event.height,
                    counts,
                )));
            }
        }
    }
    Ok(results)
}

pub fn plan_overdraw_log_batches(dimensions: &[(u32, u32)]) -> Vec<Vec<usize>> {
    const MAX_EVENTS_PER_BATCH: usize = 512;
    let mut batches = Vec::new();
    let mut start = 0usize;
    while start < dimensions.len() {
        let mut dense_bytes = 0u64;
        let mut end = start;
        while end < dimensions.len() {
            let (width, height) = dimensions[end];
            let pixels = u64::from(width) * u64::from(height);
            let cost = if pixels <= OVERDRAW_LOG_DENSE_PIXELS {
                pixels.saturating_mul(4)
            } else {
                0
            };
            let count = end - start;
            if count > 0
                && (count >= MAX_EVENTS_PER_BATCH
                    || dense_bytes.saturating_add(cost) > OVERDRAW_LOG_DECODE_BUDGET)
            {
                break;
            }
            dense_bytes = dense_bytes.saturating_add(cost);
            end += 1;
        }
        batches.push((start..end).collect());
        start = end;
    }
    batches
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverdrawRequest {
    pub event: u32,
    pub width: u32,
    pub height: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_log_separates_dense_and_sparse_events() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        for (pixel, tag) in [(1u32, 0u32), (1, 0), (3, 1), (0, 1)] {
            bytes.extend_from_slice(&pixel.to_le_bytes());
            bytes.extend_from_slice(&tag.to_le_bytes());
        }
        let decoded = decode_overdraw_log(
            &bytes,
            8,
            &[
                OverdrawLogEvent {
                    tag: 0,
                    width: 2,
                    height: 2,
                },
                OverdrawLogEvent {
                    tag: 1,
                    width: 2,
                    height: 2,
                },
            ],
        )
        .expect("decode log");
        let OverdrawSamples::Dense(first) = &decoded[0] else {
            panic!("small target decodes to a dense grid");
        };
        assert_eq!(first.counts, vec![0, 2, 0, 0]);
        let OverdrawSamples::Dense(second) = &decoded[1] else {
            panic!("small target decodes to a dense grid");
        };
        assert_eq!(second.counts, vec![1, 0, 0, 1]);
        let mut sparse_bytes = Vec::new();
        sparse_bytes.extend_from_slice(&2u32.to_le_bytes());
        sparse_bytes.extend_from_slice(&0u32.to_le_bytes());
        for _ in 0..2 {
            sparse_bytes.extend_from_slice(&5u32.to_le_bytes());
            sparse_bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        let decoded = decode_overdraw_log(
            &sparse_bytes,
            8,
            &[OverdrawLogEvent {
                tag: 0,
                width: 4096,
                height: 1025,
            }],
        )
        .expect("decode sparse log");
        let OverdrawSamples::Sparse(sparse) = &decoded[0] else {
            panic!("large target decodes to a sparse grid");
        };
        assert_eq!(sparse.counts, vec![(5, 2)]);
    }

    #[test]
    fn decode_log_rejects_overflow_out_of_range_and_duplicate_tags() {
        let mut overflow = Vec::new();
        overflow.extend_from_slice(&9u32.to_le_bytes());
        overflow.extend_from_slice(&0u32.to_le_bytes());
        let event = [OverdrawLogEvent {
            tag: 0,
            width: 1,
            height: 1,
        }];
        assert!(decode_overdraw_log(&overflow, 8, &event).is_err());
        let mut out_of_range = Vec::new();
        out_of_range.extend_from_slice(&1u32.to_le_bytes());
        out_of_range.extend_from_slice(&0u32.to_le_bytes());
        out_of_range.extend_from_slice(&5u32.to_le_bytes());
        out_of_range.extend_from_slice(&0u32.to_le_bytes());
        assert!(decode_overdraw_log(&out_of_range, 8, &event).is_err());
        let duplicate = [event[0], event[0]];
        let empty = [0u8; 8];
        assert!(decode_overdraw_log(&empty, 8, &duplicate).is_err());
    }

    #[test]
    fn log_batches_split_on_event_limit_and_dense_budget() {
        let large = [(8192u32, 8192u32); 520];
        let batches = plan_overdraw_log_batches(&large);
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].len(), 512);
        assert_eq!(batches[1].len(), 8);
        let dense = [(1024u32, 1024u32); 100];
        let batches = plan_overdraw_log_batches(&dense);
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].len(), 64);
        assert_eq!(batches[1].len(), 36);
    }
}
