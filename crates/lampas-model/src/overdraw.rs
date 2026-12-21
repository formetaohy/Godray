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
