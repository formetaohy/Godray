use crate::{TimingCounter, TimingElapsed, TimingInfo, TimingMarker, TimingPoint, TimingSpan};
use lampas_frame::{Capture, Frame, FrameOp};
use lampas_model::vulkan::PresentTimingRequest;
use lampas_model::vulkan::present_timing::{
    PresentTimingEvent, anti_lag_mode_name, anti_lag_stage_name, latency_marker_name,
    out_of_band_queue_name,
};

use crate::adapter::format::{decimal, quote, short};

fn present_timing_request_text(
    out: &mut String,
    sequence: u64,
    swapchain: lampas_core::ObjectId,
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

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_core::{GraphicsApi, ObjectId};
    use lampas_frame::Capture;
    use lampas_model::vulkan::present_timing::{
        LatencyTimingFrame, PastPresentationTiming, PresentStageTime, TimeDomainEntry,
    };
    use lampas_model::vulkan::{
        Object, Present, PresentSwapchain, PresentTimingRequest, Swapchain,
    };

    #[test]
    fn timing_text_includes_present_requests_and_queries() {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let swapchain = ObjectId::from_raw(3);
        capture.objects.insert(
            swapchain,
            None,
            "swap".to_owned(),
            Object::Swapchain(Swapchain {
                format: 44,
                extent: [64, 64],
                image_count: 2,
                present_mode: 2,
                present_timing: true,
                flags: 0x200,
                device_group_modes: 0,
                compression: None,
            }),
        );
        capture.frame_ops.push(FrameOp::Present(Present {
            sequence: 7,
            queue: 0,
            frame_index: 1,
            present_id: 4,
            device_group_mode: 0,
            swapchains: vec![PresentSwapchain {
                swapchain,
                image: ObjectId::NONE,
                image_index: 0,
                device_mask: 1,
                timing: Some(PresentTimingRequest {
                    flags: 1,
                    target_time: 100,
                    time_domain_id: 2,
                    present_stage_queries: 0x3,
                    target_time_domain_present_stage: 0x1,
                }),
            }],
            waits: Vec::new(),
        }));
        capture.frames.push(1);
        capture.present_timing.push(PresentTimingEvent::QueueSize {
            swapchain,
            result: 0,
            size: 4,
        });
        capture
            .present_timing
            .push(PresentTimingEvent::TimingProperties {
                swapchain,
                result: 0,
                counter: Some(1),
                refresh_duration: Some(16_666_666),
                refresh_interval: Some(16_666_666),
            });
        capture
            .present_timing
            .push(PresentTimingEvent::TimeDomains {
                swapchain,
                result: 0,
                counter: Some(2),
                domains: vec![TimeDomainEntry {
                    time_domain: 1_000_208_000,
                    time_domain_id: 1,
                }],
            });
        capture
            .present_timing
            .push(PresentTimingEvent::PastTimings {
                swapchain,
                result: 0,
                timing_properties_counter: 1,
                time_domains_counter: 2,
                timings: vec![PastPresentationTiming {
                    present_id: 4,
                    target_time: 100,
                    stages: vec![PresentStageTime {
                        stage: 1,
                        time: 500,
                    }],
                    time_domain: 1_000_208_000,
                    time_domain_id: 1,
                    report_complete: true,
                }],
            });
        capture
            .present_timing
            .push(PresentTimingEvent::LatencySleepMode {
                swapchain,
                low_latency_mode: true,
                low_latency_boost: false,
                minimum_interval_us: 1000,
            });
        capture
            .present_timing
            .push(PresentTimingEvent::LatencyMarker {
                swapchain,
                present_id: 4,
                marker: 0,
            });
        capture
            .present_timing
            .push(PresentTimingEvent::LatencyTimings {
                swapchain,
                queried: true,
                count: 1,
                timings: vec![LatencyTimingFrame {
                    present_id: 4,
                    input_sample_time_us: 10,
                    sim_start_time_us: 20,
                    sim_end_time_us: 30,
                    render_submit_start_time_us: 40,
                    render_submit_end_time_us: 50,
                    present_start_time_us: 60,
                    present_end_time_us: 70,
                    driver_start_time_us: 80,
                    driver_end_time_us: 90,
                    os_render_queue_start_time_us: 100,
                    os_render_queue_end_time_us: 110,
                    gpu_render_start_time_us: 120,
                    gpu_render_end_time_us: 130,
                }],
            });
        capture
            .present_timing
            .push(PresentTimingEvent::OutOfBandQueue {
                queue: 1,
                queue_type: 1,
            });
        capture
            .present_timing
            .push(PresentTimingEvent::PresentWait {
                swapchain,
                present_id: 4,
                timeout: 1000,
                result: 0,
            });
        capture
            .present_timing
            .push(PresentTimingEvent::PresentWait2 {
                swapchain,
                present_id: 4,
                timeout: 2000,
                result: 2,
            });
        capture.present_timing.push(PresentTimingEvent::AntiLag {
            mode: 1,
            max_fps: 60,
            stage: Some(0),
            frame_index: 7,
        });
        let frame = Frame::build(&capture, 1).unwrap();
        let text = timing_text(&capture, &frame);
        assert!(text.contains(
            "present-request seq=7 swapchain=#3 present-id=4 flags=0x1 target=100 domain-id=2 stages=0x3 target-stage=0x1"
        ));
        assert!(text.contains("present-queue swapchain=#3 result=success size=4"));
        assert!(text.contains(
            "present-properties swapchain=#3 result=success counter=1 refresh-duration=16666666ns refresh-interval=16666666ns"
        ));
        assert!(text.contains(
            "present-domains swapchain=#3 result=success counter=2 domains=1000208000:1"
        ));
        assert!(text.contains(
            "present-results swapchain=#3 result=success timing-counter=1 domains-counter=2 timings=1"
        ));
        assert!(text.contains(
            "present-result swapchain=#3 present-id=4 target=100 complete=true domain=1000208000 domain-id=1 stages=0x1:500"
        ));
        assert!(
            text.contains(
                "latency-mode swapchain=#3 low-latency=true boost=false interval-us=1000"
            )
        );
        assert!(text.contains("latency-marker swapchain=#3 present-id=4 marker=simulation-start"));
        assert!(text.contains("latency-timings swapchain=#3 queried=true count=1 entries=1"));
        assert!(text.contains(
            "latency-timing present-id=4 input=10 sim-start=20 sim-end=30 render-submit-start=40 render-submit-end=50 present-start=60 present-end=70 driver-start=80 driver-end=90 os-queue-start=100 os-queue-end=110 gpu-start=120 gpu-end=130"
        ));
        assert!(text.contains("latency-out-of-band queue=1 type=present"));
        assert!(
            text.contains("present-wait swapchain=#3 present-id=4 timeout=1000 result=success")
        );
        assert!(
            text.contains("present-wait2 swapchain=#3 present-id=4 timeout=2000 result=timeout")
        );
        assert!(text.contains("anti-lag mode=on max-fps=60 stage=input frame=7"));
        let mut empty = Capture::blank(GraphicsApi::Vulkan);
        empty.frames.push(1);
        let empty_frame = Frame::build(&empty, 1).unwrap();
        assert_eq!(timing_text(&empty, &empty_frame), "timing 0\n");
    }
    #[test]
    fn timing_text_and_json_report_elapsed_timer_durations() {
        use lampas_frame::capture::FrameOp;
        use lampas_frame::{Frame, QueryKind, QueryOrigin, QueryResult};
        use lampas_model::vulkan::{
            Command, Object, QueryPool, QueueInfo, Recording, Submission, SubmissionKind,
        };
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        capture.queues.insert(
            0,
            QueueInfo {
                id: 0,
                device: 0,
                family: 0,
                index: 0,
            },
        );
        let pool = ObjectId::from_raw(10);
        capture.objects.insert(
            pool,
            Some(0),
            "elapsed".to_owned(),
            Object::QueryPool(QueryPool {
                kind: QueryKind::TimeElapsed,
                query_type: 1_000_173_000,
                count: 1,
                statistics: 0,
                flags: 0,
                video_profile: None,
                video_encode_feedback: None,
                video_encode_per_partition_feedback: None,
                performance_counters: Vec::new(),
                performance_queue_family: None,
                performance_passes: None,
            }),
        );
        capture.query_results.push(
            QueryResult::new(
                pool,
                0,
                1,
                0,
                1,
                1,
                2.0,
                64,
                QueryOrigin::FrameBoundary,
                vec![2500],
                Some(vec![true]),
                1,
            )
            .expect("elapsed result"),
        );
        capture.query_index.insert((pool, 0), vec![0]);
        capture.seed_commands(
            1,
            ObjectId::from_raw(101),
            vec![
                Command::BeginQuery {
                    pool,
                    query: 0,
                    flags: 0,
                    index: 0,
                },
                Command::EndQuery {
                    pool,
                    query: 0,
                    index: 0,
                },
            ],
        );
        capture.frame_ops.push(FrameOp::Submit(Submission {
            sequence: 1,
            queue: 0,
            frame_index: 1,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: vec![Recording {
                buffer: ObjectId::from_raw(101),
                recording: 1,
            }],
            waits: Vec::new(),
            signals: Vec::new(),
            fence: ObjectId::NONE,
            counter_pass_index: None,
        }));
        capture.frames.push(1);
        let frame = Frame::build(&capture, 1).unwrap();
        let text = timing_text(&capture, &frame);
        assert!(
            text.contains("elapsed event end pool query depth ns label"),
            "{text}"
        );
        assert!(text.contains(" 5000 "), "{text}");
        assert!(!text.contains("ticks"), "{text}");
        let info = super::timing(&capture, &frame).expect("timing info");
        assert_eq!(info.elapsed.len(), 1);
        assert_eq!(info.elapsed[0].nanoseconds, 5000.0);
        let view = crate::view::TimingView::new(1, Some(info));
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["elapsed"][0]["nanoseconds"], 5000.0);
        assert_eq!(json["elapsed"][0]["query"], 0);
    }
}
