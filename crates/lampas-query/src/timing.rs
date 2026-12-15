use lampas_core::ObjectId;

#[derive(Clone, Debug)]
pub struct TimestampSample {
    pub event: u32,
    pub heap: ObjectId,
    pub query: u32,
    pub ticks: u64,
    pub nanoseconds: f64,
}

#[derive(Clone, Debug)]
pub struct QueryValues {
    pub heap: ObjectId,
    pub query_type: u32,
    pub counters: u32,
    pub values: Vec<u64>,
}

#[derive(Clone, Debug)]
pub struct TimingSpan {
    pub event: u32,
    pub label: String,
    pub pool: ObjectId,
    pub depth: u32,
    pub begin: u32,
    pub end: u32,
    pub start_nanoseconds: f64,
    pub nanoseconds: f64,
}

#[derive(Clone, Debug)]
pub struct TimingPoint {
    pub event: u32,
    pub label: String,
    pub pool: ObjectId,
    pub query: u32,
    pub nanoseconds: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct TimingCounter {
    pub event: u32,
    pub label: String,
    pub pool: ObjectId,
    pub query: u32,
    pub depth: u32,
    pub statistics: Vec<(String, u64)>,
}

#[derive(Clone, Debug)]
pub struct TimingMarker {
    pub event: u32,
    pub label: String,
    pub pool: ObjectId,
    pub query: u32,
}

#[derive(Clone, Debug, Default)]
pub struct TimingInfo {
    pub device: Option<u32>,
    pub period_nanoseconds: Option<f32>,
    pub valid_bits: Option<u32>,
    pub wall_clock_offset_nanoseconds: Option<i64>,
    pub max_deviation: Option<u64>,
    pub timestamp_frequency: u64,
    pub samples: Vec<TimestampSample>,
    pub queries: Vec<QueryValues>,
    pub spans: Vec<TimingSpan>,
    pub points: Vec<TimingPoint>,
    pub counters: Vec<TimingCounter>,
    pub unpaired: Vec<TimingMarker>,
    pub unavailable: Vec<TimingMarker>,
}

impl TimingInfo {
    pub fn total_nanoseconds(&self) -> f64 {
        let mut intervals: Vec<(f64, f64)> = self
            .spans
            .iter()
            .filter(|span| span.nanoseconds.is_finite())
            .map(|span| {
                (
                    span.start_nanoseconds,
                    span.start_nanoseconds + span.nanoseconds,
                )
            })
            .collect();
        intervals.sort_by(|left, right| left.0.total_cmp(&right.0));
        let mut total = 0.0;
        let mut reach = f64::NEG_INFINITY;
        for (start, end) in intervals {
            if end <= reach {
                continue;
            }
            let begin = start.max(reach);
            total += end - begin;
            reach = end;
        }
        total
    }
}
