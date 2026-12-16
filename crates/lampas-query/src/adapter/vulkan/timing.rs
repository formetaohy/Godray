use crate::{TimingCounter, TimingInfo, TimingMarker, TimingPoint, TimingSpan};
use lampas_frame::{Capture, Frame};

use crate::adapter::format::{decimal, quote, short};

pub fn timing(capture: &Capture, frame: &Frame) -> Option<TimingInfo> {
    let source = lampas_frame::Timing::measure(capture, frame)?;
    Some(TimingInfo {
        device: source.device,
        period_nanoseconds: source.period,
        valid_bits: source.valid_bits,
        wall_clock_offset_nanoseconds: source.wall_clock_offset_nanoseconds,
        max_deviation: source.max_deviation,
        timestamp_frequency: 0,
        samples: Vec::new(),
        queries: Vec::new(),
        spans: source
            .spans
            .iter()
            .map(|span| TimingSpan {
                event: span.event,
                label: span.label.clone(),
                pool: span.pool,
                depth: span.depth,
                begin: span.begin,
                end: span.end,
                start_nanoseconds: span.start_nanoseconds,
                nanoseconds: span.nanoseconds,
            })
            .collect(),
        points: source
            .points
            .iter()
            .map(|point| TimingPoint {
                event: point.event,
                label: point.label.clone(),
                pool: point.pool,
                query: point.query,
                nanoseconds: point.nanoseconds,
            })
            .collect(),
        counters: source
            .counters
            .iter()
            .map(|counter| TimingCounter {
                event: counter.event,
                label: counter.label.clone(),
                pool: counter.pool,
                query: counter.query,
                depth: counter.depth,
                statistics: counter
                    .statistics
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), *value))
                    .collect(),
            })
            .collect(),
        unpaired: source
            .unpaired
            .iter()
            .map(|marker| TimingMarker {
                event: marker.event,
                label: marker.label.clone(),
                pool: marker.pool,
                query: marker.query,
            })
            .collect(),
        unavailable: source
            .unavailable
            .iter()
            .map(|marker| TimingMarker {
                event: marker.event,
                label: marker.label.clone(),
                pool: marker.pool,
                query: marker.query,
            })
            .collect(),
    })
}

pub fn timing_text(capture: &Capture, frame: &Frame) -> String {
    let Some(timing) = timing(capture, frame) else {
        return "timing 0\n".to_owned();
    };
    let mut out = String::new();
    out.push_str(&format!(
        "device {} period={} valid={}\n",
        timing
            .device
            .map(|device| device.to_string())
            .unwrap_or_else(|| "-".to_owned()),
        timing
            .period_nanoseconds
            .map(|period| format!("{}ns", short(f64::from(period))))
            .unwrap_or_else(|| "-".to_owned()),
        timing
            .valid_bits
            .map(|bits| bits.to_string())
            .unwrap_or_else(|| "-".to_owned())
    ));
    if let Some(offset) = timing.wall_clock_offset_nanoseconds {
        out.push_str(&format!(
            "clock offset={}ns deviation={}\n",
            short(offset as f64),
            timing
                .max_deviation
                .map(|value| format!("{}ns", short(value as f64)))
                .unwrap_or_else(|| "-".to_owned())
        ));
    }
    if timing.spans.is_empty() {
        out.push_str("spans 0\n");
    } else {
        let total = timing.total_nanoseconds();
        out.push_str("event pool queries ns share label\n");
        for span in &timing.spans {
            let share = if total > 0.0 {
                span.nanoseconds / total * 100.0
            } else {
                0.0
            };
            out.push_str(&format!(
                "{} {} {}..{} {} {}% {}\n",
                span.event,
                span.pool.raw(),
                span.begin,
                span.end,
                decimal(span.nanoseconds, 3),
                decimal(share, 1),
                quote(&span.label)
            ));
        }
        out.push_str(&format!("total {}ns\n", decimal(total, 3)));
    }
    if !timing.points.is_empty() {
        out.push_str("event pool query ns\n");
        for point in &timing.points {
            out.push_str(&format!(
                "{} {} {} {}\n",
                point.event,
                point.pool.raw(),
                point.query,
                point
                    .nanoseconds
                    .map(|value| decimal(value, 3))
                    .unwrap_or_else(|| "-".to_owned())
            ));
        }
    }
    if !timing.counters.is_empty() {
        out.push_str("event pool query stats label\n");
        for counter in &timing.counters {
            out.push_str(&format!(
                "{} {} {} {} {}\n",
                counter.event,
                counter.pool.raw(),
                counter.query,
                counter
                    .statistics
                    .iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect::<Vec<_>>()
                    .join(","),
                quote(&counter.label)
            ));
        }
    }
    for entry in &timing.unpaired {
        out.push_str(&format!(
            "unpaired event={} pool={} query={}\n",
            entry.event,
            entry.pool.raw(),
            entry.query
        ));
    }
    for entry in &timing.unavailable {
        out.push_str(&format!(
            "unavailable event={} pool={} query={}\n",
            entry.event,
            entry.pool.raw(),
            entry.query
        ));
    }
    out
}
