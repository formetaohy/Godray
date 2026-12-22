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
pub struct OverdrawRequest {
    pub event: u32,
    pub width: u32,
    pub height: u32,
}

pub const OVERDRAW_BATCH_ALIGNMENT: u64 = 512;
pub const OVERDRAW_BATCH_BUDGET: u64 = 256 * 1024 * 1024;
pub const OVERDRAW_BATCH_MAX_EVENTS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverdrawBatchPlacement {
    pub index: usize,
    pub offset: u64,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverdrawBatch {
    pub total_bytes: u64,
    pub slots: Vec<OverdrawBatchPlacement>,
}

pub fn plan_overdraw_batches(sizes: &[u64]) -> Result<Vec<OverdrawBatch>, String> {
    let mut batches = Vec::new();
    let mut start = 0usize;
    while start < sizes.len() {
        let mut total = 0u64;
        let mut slots = Vec::new();
        let mut end = start;
        while end < sizes.len() {
            let size = sizes[end];
            let aligned = size
                .checked_add(OVERDRAW_BATCH_ALIGNMENT - 1)
                .map(|value| value & !(OVERDRAW_BATCH_ALIGNMENT - 1))
                .ok_or_else(|| "overdraw batch slot size overflows".to_owned())?;
            let count = end - start;
            if count > 0
                && (count >= OVERDRAW_BATCH_MAX_EVENTS
                    || total.saturating_add(aligned) > OVERDRAW_BATCH_BUDGET)
            {
                break;
            }
            total = total
                .checked_add(aligned)
                .ok_or_else(|| "overdraw batch size overflows".to_owned())?;
            slots.push(OverdrawBatchPlacement {
                index: end,
                offset: total - aligned,
                size,
            });
            end += 1;
        }
        batches.push(OverdrawBatch {
            total_bytes: total,
            slots,
        });
        start = end;
    }
    Ok(batches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batches_align_slots_and_split_on_budget_and_event_limit() {
        let sizes = vec![100u64, 1024, 600];
        let batches = plan_overdraw_batches(&sizes).expect("batch plan");
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].slots[0].offset, 0);
        assert_eq!(batches[0].slots[0].size, 100);
        assert_eq!(batches[0].slots[1].offset, 512);
        assert_eq!(batches[0].slots[2].offset, 1536);
        assert_eq!(batches[0].total_bytes, 2560);

        let many = vec![OVERDRAW_BATCH_ALIGNMENT; OVERDRAW_BATCH_MAX_EVENTS + 1];
        let batches = plan_overdraw_batches(&many).expect("event limit split");
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].slots.len(), OVERDRAW_BATCH_MAX_EVENTS);
        assert_eq!(batches[1].slots.len(), 1);

        let large = OVERDRAW_BATCH_BUDGET / 2;
        let batches = plan_overdraw_batches(&[large, large, large]).expect("budget split");
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].slots.len(), 2);
        assert_eq!(batches[1].slots.len(), 1);

        let oversized = plan_overdraw_batches(&[OVERDRAW_BATCH_BUDGET + 1])
            .expect("single oversized event stays alone");
        assert_eq!(oversized.len(), 1);
        assert_eq!(oversized[0].slots.len(), 1);

        assert!(plan_overdraw_batches(&[u64::MAX]).is_err());
    }
}
