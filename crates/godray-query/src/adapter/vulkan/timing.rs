use crate::{TimingCounter, TimingElapsed, TimingInfo, TimingMarker, TimingPoint, TimingSpan};
use godray_model::vulkan::PresentTimingRequest;
use godray_model::vulkan::present_timing::{
    PresentTimingEvent, anti_lag_mode_name, anti_lag_stage_name, latency_marker_name,
    out_of_band_queue_name,
};
use godray_vulkan::frame::{Capture, Frame, FrameOp};

use crate::adapter::format::{decimal, quote, short};

fn present_timing_request_text(
    out: &mut String,
    sequence: u64,
    swapchain: godray_core::ObjectId,
    present_id: u64,
    timing: &PresentTimingRequest,
) {
    out.push_str(&format!(
        "present-request seq={sequence} swapchain=#{} present-id={present_id} flags=0x{:x} target={} domain-id={} stages=0x{:x} target-stage=0x{:x}\n",
        swapchain.raw(),
        timing.flags,
        timing.target_time,
        timing.time_domain_id,
        timing.present_stage_queries,
        timing.target_time_domain_present_stage
    ));
}

fn present_timing_text(capture: &Capture, frame: &Frame) -> String {
    let mut out = String::new();
    let mut count = capture.present_timing.len();
    let mut requests = String::new();
    for operation in capture.frame_ops_for(frame.frame) {
        if let FrameOp::Present(present) = operation {
            for entry in &present.swapchains {
                if let Some(timing) = &entry.timing {
                    present_timing_request_text(
                        &mut requests,
                        present.sequence,
                        entry.swapchain,
                        present.present_id,
                        timing,
                    );
                    count += 1;
                }
            }
        }
    }
    if count == 0 {
        return out;
    }
    out.push_str(&requests);
    out.push_str(&format!(
        "present-timings {}\n",
        capture.present_timing.len()
    ));
    for event in &capture.present_timing {
        match event {
            PresentTimingEvent::QueueSize {
                swapchain,
                result,
                size,
            } => {
                out.push_str(&format!(
                    "present-queue swapchain=#{} result={} size={size}\n",
                    swapchain.raw(),
                    crate::adapter::vulkan::fault::result_name(*result)
                ));
            }
            PresentTimingEvent::TimingProperties {
                swapchain,
                result,
                counter,
                refresh_duration,
                refresh_interval,
            } => {
                out.push_str(&format!(
                    "present-properties swapchain=#{} result={} counter={} refresh-duration={} refresh-interval={}\n",
                    swapchain.raw(),
                    crate::adapter::vulkan::fault::result_name(*result),
                    counter.map(|value| value.to_string()).unwrap_or_else(|| "-".to_owned()),
                    refresh_duration
                        .map(|value| format!("{value}ns"))
                        .unwrap_or_else(|| "-".to_owned()),
                    refresh_interval
                        .map(|value| format!("{value}ns"))
                        .unwrap_or_else(|| "-".to_owned())
                ));
            }
            PresentTimingEvent::TimeDomains {
                swapchain,
                result,
                counter,
                domains,
            } => {
                let domains = domains
                    .iter()
                    .map(|entry| format!("{}:{}", entry.time_domain, entry.time_domain_id))
                    .collect::<Vec<_>>()
                    .join(",");
                out.push_str(&format!(
                    "present-domains swapchain=#{} result={} counter={} domains={}\n",
                    swapchain.raw(),
                    crate::adapter::vulkan::fault::result_name(*result),
                    counter
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "-".to_owned()),
                    if domains.is_empty() { "-" } else { &domains }
                ));
            }
            PresentTimingEvent::PastTimings {
                swapchain,
                result,
                timing_properties_counter,
                time_domains_counter,
                timings,
            } => {
                out.push_str(&format!(
                    "present-results swapchain=#{} result={} timing-counter={timing_properties_counter} domains-counter={time_domains_counter} timings={}\n",
                    swapchain.raw(),
                    crate::adapter::vulkan::fault::result_name(*result),
                    timings.len()
                ));
                for timing in timings {
                    let stages = timing
                        .stages
                        .iter()
                        .map(|stage| format!("0x{:x}:{}", stage.stage, stage.time))
                        .collect::<Vec<_>>()
                        .join(",");
                    out.push_str(&format!(
                        "present-result swapchain=#{} present-id={} target={} complete={} domain={} domain-id={} stages={}\n",
                        swapchain.raw(),
                        timing.present_id,
                        timing.target_time,
                        timing.report_complete,
                        timing.time_domain,
                        timing.time_domain_id,
                        if stages.is_empty() { "-" } else { &stages }
                    ));
                }
            }
            PresentTimingEvent::LatencySleepMode {
                swapchain,
                low_latency_mode,
                low_latency_boost,
                minimum_interval_us,
            } => {
                out.push_str(&format!(
                    "latency-mode swapchain=#{} low-latency={} boost={} interval-us={minimum_interval_us}\n",
                    swapchain.raw(),
                    low_latency_mode,
                    low_latency_boost
                ));
            }
            PresentTimingEvent::LatencySleep {
                swapchain,
                semaphore,
                value,
                result,
            } => {
                out.push_str(&format!(
                    "latency-sleep swapchain=#{} semaphore=#{} value={value} result={}\n",
                    swapchain.raw(),
                    semaphore.raw(),
                    crate::adapter::vulkan::fault::result_name(*result)
                ));
            }
            PresentTimingEvent::LatencyMarker {
                swapchain,
                present_id,
                marker,
            } => {
                out.push_str(&format!(
                    "latency-marker swapchain=#{} present-id={present_id} marker={}\n",
                    swapchain.raw(),
                    latency_marker_name(*marker)
                ));
            }
            PresentTimingEvent::LatencyTimings {
                swapchain,
                queried,
                count,
                timings,
            } => {
                out.push_str(&format!(
                    "latency-timings swapchain=#{} queried={} count={count} entries={}\n",
                    swapchain.raw(),
                    queried,
                    timings.len()
                ));
                for timing in timings {
                    out.push_str(&format!(
                        "latency-timing present-id={} input={} sim-start={} sim-end={} render-submit-start={} render-submit-end={} present-start={} present-end={} driver-start={} driver-end={} os-queue-start={} os-queue-end={} gpu-start={} gpu-end={}\n",
                        timing.present_id,
                        timing.input_sample_time_us,
                        timing.sim_start_time_us,
                        timing.sim_end_time_us,
                        timing.render_submit_start_time_us,
                        timing.render_submit_end_time_us,
                        timing.present_start_time_us,
                        timing.present_end_time_us,
                        timing.driver_start_time_us,
                        timing.driver_end_time_us,
                        timing.os_render_queue_start_time_us,
                        timing.os_render_queue_end_time_us,
                        timing.gpu_render_start_time_us,
                        timing.gpu_render_end_time_us
                    ));
                }
            }
            PresentTimingEvent::OutOfBandQueue { queue, queue_type } => {
                out.push_str(&format!(
                    "latency-out-of-band queue={queue} type={}\n",
                    out_of_band_queue_name(*queue_type)
                ));
            }
            PresentTimingEvent::PresentWait {
                swapchain,
                present_id,
                timeout,
                result,
            } => {
                out.push_str(&format!(
                    "present-wait swapchain=#{} present-id={present_id} timeout={timeout} result={}\n",
                    swapchain.raw(),
                    crate::adapter::vulkan::fault::result_name(*result)
                ));
            }
            PresentTimingEvent::PresentWait2 {
                swapchain,
                present_id,
                timeout,
                result,
            } => {
                out.push_str(&format!(
                    "present-wait2 swapchain=#{} present-id={present_id} timeout={timeout} result={}\n",
                    swapchain.raw(),
                    crate::adapter::vulkan::fault::result_name(*result)
                ));
            }
            PresentTimingEvent::AntiLag {
                mode,
                max_fps,
                stage,
                frame_index,
            } => {
                out.push_str(&format!(
                    "anti-lag mode={} max-fps={max_fps} stage={} frame={frame_index}\n",
                    anti_lag_mode_name(*mode),
                    anti_lag_stage_name(*stage)
                ));
            }
        }
    }
    out
}

pub fn timing(capture: &Capture, frame: &Frame) -> Option<TimingInfo> {
    let source = godray_vulkan::frame::Timing::measure(capture, frame)?;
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
        elapsed: source
            .elapsed
            .iter()
            .map(|entry| TimingElapsed {
                event: entry.event,
                end_event: entry.end_event,
                label: entry.label.clone(),
                pool: entry.pool,
                query: entry.query,
                depth: entry.depth,
                nanoseconds: entry.nanoseconds,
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
                    .map(|(name, value)| (name.clone(), *value))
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
    let present = present_timing_text(capture, frame);
    let Some(timing) = timing(capture, frame) else {
        if present.is_empty() {
            return "timing 0\n".to_owned();
        }
        return format!("timing 0\n{present}");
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
    out.push_str(&crate::adapter::query_report::elapsed_text(&timing));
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
    out.push_str(&present);
    out
}
