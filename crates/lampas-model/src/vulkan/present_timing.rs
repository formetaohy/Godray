use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::codec::{get_vec, put_vec};
use crate::error::{Error, Result};

pub const EVENT_QUEUE_SIZE: u32 = 0;
pub const EVENT_TIMING_PROPERTIES: u32 = 1;
pub const EVENT_TIME_DOMAINS: u32 = 2;
pub const EVENT_PAST_TIMINGS: u32 = 3;
pub const EVENT_LATENCY_SLEEP_MODE: u32 = 4;
pub const EVENT_LATENCY_SLEEP: u32 = 5;
pub const EVENT_LATENCY_MARKER: u32 = 6;
pub const EVENT_LATENCY_TIMINGS: u32 = 7;
pub const EVENT_OUT_OF_BAND_QUEUE: u32 = 8;
pub const EVENT_PRESENT_WAIT: u32 = 9;
pub const EVENT_PRESENT_WAIT2: u32 = 10;
pub const EVENT_ANTI_LAG: u32 = 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeDomainEntry {
    pub time_domain: u32,
    pub time_domain_id: u64,
}

impl TimeDomainEntry {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.time_domain);
        writer.u64(self.time_domain_id);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            time_domain: reader.u32()?,
            time_domain_id: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentStageTime {
    pub stage: u32,
    pub time: u64,
}

impl PresentStageTime {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.stage);
        writer.u64(self.time);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            stage: reader.u32()?,
            time: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastPresentationTiming {
    pub present_id: u64,
    pub target_time: u64,
    pub stages: Vec<PresentStageTime>,
    pub time_domain: u32,
    pub time_domain_id: u64,
    pub report_complete: bool,
}

impl PastPresentationTiming {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.present_id);
        writer.u64(self.target_time);
        put_vec(writer, &self.stages, |writer, stage| {
            stage.encode(writer);
            Ok(())
        })?;
        writer.u32(self.time_domain);
        writer.u64(self.time_domain_id);
        writer.bool(self.report_complete);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            present_id: reader.u64()?,
            target_time: reader.u64()?,
            stages: get_vec(reader, PresentStageTime::decode)?,
            time_domain: reader.u32()?,
            time_domain_id: reader.u64()?,
            report_complete: reader.bool()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LatencyTimingFrame {
    pub present_id: u64,
    pub input_sample_time_us: u64,
    pub sim_start_time_us: u64,
    pub sim_end_time_us: u64,
    pub render_submit_start_time_us: u64,
    pub render_submit_end_time_us: u64,
    pub present_start_time_us: u64,
    pub present_end_time_us: u64,
    pub driver_start_time_us: u64,
    pub driver_end_time_us: u64,
    pub os_render_queue_start_time_us: u64,
    pub os_render_queue_end_time_us: u64,
    pub gpu_render_start_time_us: u64,
    pub gpu_render_end_time_us: u64,
}

impl LatencyTimingFrame {
    fn encode(&self, writer: &mut Writer) {
        for value in self.values() {
            writer.u64(value);
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            present_id: reader.u64()?,
            input_sample_time_us: reader.u64()?,
            sim_start_time_us: reader.u64()?,
            sim_end_time_us: reader.u64()?,
            render_submit_start_time_us: reader.u64()?,
            render_submit_end_time_us: reader.u64()?,
            present_start_time_us: reader.u64()?,
            present_end_time_us: reader.u64()?,
            driver_start_time_us: reader.u64()?,
            driver_end_time_us: reader.u64()?,
            os_render_queue_start_time_us: reader.u64()?,
            os_render_queue_end_time_us: reader.u64()?,
            gpu_render_start_time_us: reader.u64()?,
            gpu_render_end_time_us: reader.u64()?,
        })
    }

    fn values(&self) -> [u64; 14] {
        [
            self.present_id,
            self.input_sample_time_us,
            self.sim_start_time_us,
            self.sim_end_time_us,
            self.render_submit_start_time_us,
            self.render_submit_end_time_us,
            self.present_start_time_us,
            self.present_end_time_us,
            self.driver_start_time_us,
            self.driver_end_time_us,
            self.os_render_queue_start_time_us,
            self.os_render_queue_end_time_us,
            self.gpu_render_start_time_us,
            self.gpu_render_end_time_us,
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresentTimingEvent {
    QueueSize {
        swapchain: ObjectId,
        result: i32,
        size: u32,
    },
    TimingProperties {
        swapchain: ObjectId,
        result: i32,
        counter: Option<u64>,
        refresh_duration: Option<u64>,
        refresh_interval: Option<u64>,
    },
    TimeDomains {
        swapchain: ObjectId,
        result: i32,
        counter: Option<u64>,
        domains: Vec<TimeDomainEntry>,
    },
    PastTimings {
        swapchain: ObjectId,
        result: i32,
        timing_properties_counter: u64,
        time_domains_counter: u64,
        timings: Vec<PastPresentationTiming>,
    },
    LatencySleepMode {
        swapchain: ObjectId,
        low_latency_mode: bool,
        low_latency_boost: bool,
        minimum_interval_us: u32,
    },
    LatencySleep {
        swapchain: ObjectId,
        semaphore: ObjectId,
        value: u64,
        result: i32,
    },
    LatencyMarker {
        swapchain: ObjectId,
        present_id: u64,
        marker: u32,
    },
    LatencyTimings {
        swapchain: ObjectId,
        queried: bool,
        count: u32,
        timings: Vec<LatencyTimingFrame>,
    },
    OutOfBandQueue {
        queue: u32,
        queue_type: u32,
    },
    PresentWait {
        swapchain: ObjectId,
        present_id: u64,
        timeout: u64,
        result: i32,
    },
    PresentWait2 {
        swapchain: ObjectId,
        present_id: u64,
        timeout: u64,
        result: i32,
    },
    AntiLag {
        mode: u32,
        max_fps: u32,
        stage: Option<u32>,
        frame_index: u64,
    },
}

impl PresentTimingEvent {
    pub fn swapchain(&self) -> ObjectId {
        match self {
            Self::QueueSize { swapchain, .. }
            | Self::TimingProperties { swapchain, .. }
            | Self::TimeDomains { swapchain, .. }
            | Self::PastTimings { swapchain, .. }
            | Self::LatencySleepMode { swapchain, .. }
            | Self::LatencySleep { swapchain, .. }
            | Self::LatencyMarker { swapchain, .. }
            | Self::LatencyTimings { swapchain, .. }
            | Self::PresentWait { swapchain, .. }
            | Self::PresentWait2 { swapchain, .. } => *swapchain,
            Self::OutOfBandQueue { .. } | Self::AntiLag { .. } => ObjectId::NONE,
        }
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::QueueSize {
                swapchain,
                result,
                size,
            } => {
                writer.u32(EVENT_QUEUE_SIZE);
                writer.u32(swapchain.raw());
                writer.i32(*result);
                writer.u32(*size);
            }
            Self::TimingProperties {
                swapchain,
                result,
                counter,
                refresh_duration,
                refresh_interval,
            } => {
                writer.u32(EVENT_TIMING_PROPERTIES);
                writer.u32(swapchain.raw());
                writer.i32(*result);
                crate::codec::put_option_u64(writer, *counter);
                crate::codec::put_option_u64(writer, *refresh_duration);
                crate::codec::put_option_u64(writer, *refresh_interval);
            }
            Self::TimeDomains {
                swapchain,
                result,
                counter,
                domains,
            } => {
                writer.u32(EVENT_TIME_DOMAINS);
                writer.u32(swapchain.raw());
                writer.i32(*result);
                crate::codec::put_option_u64(writer, *counter);
                put_vec(writer, domains, |writer, entry| {
                    entry.encode(writer);
                    Ok(())
                })?;
            }
            Self::PastTimings {
                swapchain,
                result,
                timing_properties_counter,
                time_domains_counter,
                timings,
            } => {
                writer.u32(EVENT_PAST_TIMINGS);
                writer.u32(swapchain.raw());
                writer.i32(*result);
                writer.u64(*timing_properties_counter);
                writer.u64(*time_domains_counter);
                put_vec(writer, timings, |writer, timing| timing.encode(writer))?;
            }
            Self::LatencySleepMode {
                swapchain,
                low_latency_mode,
                low_latency_boost,
                minimum_interval_us,
            } => {
                writer.u32(EVENT_LATENCY_SLEEP_MODE);
                writer.u32(swapchain.raw());
                writer.bool(*low_latency_mode);
                writer.bool(*low_latency_boost);
                writer.u32(*minimum_interval_us);
            }
            Self::LatencySleep {
                swapchain,
                semaphore,
                value,
                result,
            } => {
                writer.u32(EVENT_LATENCY_SLEEP);
                writer.u32(swapchain.raw());
                writer.u32(semaphore.raw());
                writer.u64(*value);
                writer.i32(*result);
            }
            Self::LatencyMarker {
                swapchain,
                present_id,
                marker,
            } => {
                writer.u32(EVENT_LATENCY_MARKER);
                writer.u32(swapchain.raw());
                writer.u64(*present_id);
                writer.u32(*marker);
            }
            Self::LatencyTimings {
                swapchain,
                queried,
                count,
                timings,
            } => {
                writer.u32(EVENT_LATENCY_TIMINGS);
                writer.u32(swapchain.raw());
                writer.bool(*queried);
                writer.u32(*count);
                put_vec(writer, timings, |writer, timing| {
                    timing.encode(writer);
                    Ok(())
                })?;
            }
            Self::OutOfBandQueue { queue, queue_type } => {
                writer.u32(EVENT_OUT_OF_BAND_QUEUE);
                writer.u32(*queue);
                writer.u32(*queue_type);
            }
            Self::PresentWait {
                swapchain,
                present_id,
                timeout,
                result,
            } => {
                writer.u32(EVENT_PRESENT_WAIT);
                writer.u32(swapchain.raw());
                writer.u64(*present_id);
                writer.u64(*timeout);
                writer.i32(*result);
            }
            Self::PresentWait2 {
                swapchain,
                present_id,
                timeout,
                result,
            } => {
                writer.u32(EVENT_PRESENT_WAIT2);
                writer.u32(swapchain.raw());
                writer.u64(*present_id);
                writer.u64(*timeout);
                writer.i32(*result);
            }
            Self::AntiLag {
                mode,
                max_fps,
                stage,
                frame_index,
            } => {
                writer.u32(EVENT_ANTI_LAG);
                writer.u32(*mode);
                writer.u32(*max_fps);
                crate::codec::put_option_u64(writer, stage.map(u64::from));
                writer.u64(*frame_index);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u32()?;
        match tag {
            EVENT_QUEUE_SIZE => Ok(Self::QueueSize {
                swapchain: ObjectId::from_raw(reader.u32()?),
                result: reader.i32()?,
                size: reader.u32()?,
            }),
            EVENT_TIMING_PROPERTIES => Ok(Self::TimingProperties {
                swapchain: ObjectId::from_raw(reader.u32()?),
                result: reader.i32()?,
                counter: crate::codec::get_option_u64(reader)?,
                refresh_duration: crate::codec::get_option_u64(reader)?,
                refresh_interval: crate::codec::get_option_u64(reader)?,
            }),
            EVENT_TIME_DOMAINS => Ok(Self::TimeDomains {
                swapchain: ObjectId::from_raw(reader.u32()?),
                result: reader.i32()?,
                counter: crate::codec::get_option_u64(reader)?,
                domains: get_vec(reader, TimeDomainEntry::decode)?,
            }),
            EVENT_PAST_TIMINGS => Ok(Self::PastTimings {
                swapchain: ObjectId::from_raw(reader.u32()?),
                result: reader.i32()?,
                timing_properties_counter: reader.u64()?,
                time_domains_counter: reader.u64()?,
                timings: get_vec(reader, PastPresentationTiming::decode)?,
            }),
            EVENT_LATENCY_SLEEP_MODE => Ok(Self::LatencySleepMode {
                swapchain: ObjectId::from_raw(reader.u32()?),
                low_latency_mode: reader.bool()?,
                low_latency_boost: reader.bool()?,
                minimum_interval_us: reader.u32()?,
            }),
            EVENT_LATENCY_SLEEP => Ok(Self::LatencySleep {
                swapchain: ObjectId::from_raw(reader.u32()?),
                semaphore: ObjectId::from_raw(reader.u32()?),
                value: reader.u64()?,
                result: reader.i32()?,
            }),
            EVENT_LATENCY_MARKER => Ok(Self::LatencyMarker {
                swapchain: ObjectId::from_raw(reader.u32()?),
                present_id: reader.u64()?,
                marker: reader.u32()?,
            }),
            EVENT_LATENCY_TIMINGS => Ok(Self::LatencyTimings {
                swapchain: ObjectId::from_raw(reader.u32()?),
                queried: reader.bool()?,
                count: reader.u32()?,
                timings: get_vec(reader, LatencyTimingFrame::decode)?,
            }),
            EVENT_OUT_OF_BAND_QUEUE => Ok(Self::OutOfBandQueue {
                queue: reader.u32()?,
                queue_type: reader.u32()?,
            }),
            EVENT_PRESENT_WAIT => Ok(Self::PresentWait {
                swapchain: ObjectId::from_raw(reader.u32()?),
                present_id: reader.u64()?,
                timeout: reader.u64()?,
                result: reader.i32()?,
            }),
            EVENT_PRESENT_WAIT2 => Ok(Self::PresentWait2 {
                swapchain: ObjectId::from_raw(reader.u32()?),
                present_id: reader.u64()?,
                timeout: reader.u64()?,
                result: reader.i32()?,
            }),
            EVENT_ANTI_LAG => {
                let mode = reader.u32()?;
                let max_fps = reader.u32()?;
                let stage = match crate::codec::get_option_u64(reader)? {
                    Some(value) => Some(u32::try_from(value).map_err(|_| Error::OutOfRange {
                        kind: "anti lag stage",
                        value,
                        limit: u64::from(u32::MAX),
                    })?),
                    None => None,
                };
                Ok(Self::AntiLag {
                    mode,
                    max_fps,
                    stage,
                    frame_index: reader.u64()?,
                })
            }
            other => Err(Error::UnknownTag {
                kind: "present timing event",
                value: other,
            }),
        }
    }
}

pub const SWAPCHAIN_CREATE_PRESENT_TIMING_BIT: u32 = 0x0000_0200;

pub fn present_timing_swapchain_flag(flags: u32) -> bool {
    flags & SWAPCHAIN_CREATE_PRESENT_TIMING_BIT != 0
}

pub fn latency_marker_name(marker: u32) -> &'static str {
    match marker {
        0 => "simulation-start",
        1 => "simulation-end",
        2 => "render-submit-start",
        3 => "render-submit-end",
        4 => "present-start",
        5 => "present-end",
        6 => "input-sample",
        7 => "trigger-flash",
        8 => "out-of-band-render-submit-start",
        9 => "out-of-band-render-submit-end",
        10 => "out-of-band-present-start",
        11 => "out-of-band-present-end",
        _ => "unknown",
    }
}

pub fn out_of_band_queue_name(queue_type: u32) -> &'static str {
    match queue_type {
        0 => "render",
        1 => "present",
        _ => "unknown",
    }
}

pub fn anti_lag_mode_name(mode: u32) -> &'static str {
    match mode {
        0 => "driver-control",
        1 => "on",
        2 => "off",
        _ => "unknown",
    }
}

pub fn anti_lag_stage_name(stage: Option<u32>) -> &'static str {
    match stage {
        Some(0) => "input",
        Some(1) => "present",
        Some(_) => "unknown",
        None => "-",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presentation_events_round_trip() {
        let events = [
            PresentTimingEvent::LatencySleepMode {
                swapchain: ObjectId::from_raw(3),
                low_latency_mode: true,
                low_latency_boost: false,
                minimum_interval_us: 1000,
            },
            PresentTimingEvent::LatencySleep {
                swapchain: ObjectId::from_raw(3),
                semaphore: ObjectId::from_raw(4),
                value: 9,
                result: 0,
            },
            PresentTimingEvent::LatencyMarker {
                swapchain: ObjectId::from_raw(3),
                present_id: 12,
                marker: 4,
            },
            PresentTimingEvent::LatencyTimings {
                swapchain: ObjectId::from_raw(3),
                queried: true,
                count: 1,
                timings: vec![LatencyTimingFrame {
                    present_id: 12,
                    input_sample_time_us: 1,
                    sim_start_time_us: 2,
                    sim_end_time_us: 3,
                    render_submit_start_time_us: 4,
                    render_submit_end_time_us: 5,
                    present_start_time_us: 6,
                    present_end_time_us: 7,
                    driver_start_time_us: 8,
                    driver_end_time_us: 9,
                    os_render_queue_start_time_us: 10,
                    os_render_queue_end_time_us: 11,
                    gpu_render_start_time_us: 12,
                    gpu_render_end_time_us: 13,
                }],
            },
            PresentTimingEvent::OutOfBandQueue {
                queue: 2,
                queue_type: 1,
            },
            PresentTimingEvent::PresentWait {
                swapchain: ObjectId::from_raw(3),
                present_id: 12,
                timeout: 100,
                result: 0,
            },
            PresentTimingEvent::PresentWait2 {
                swapchain: ObjectId::from_raw(3),
                present_id: 12,
                timeout: 200,
                result: 1,
            },
            PresentTimingEvent::AntiLag {
                mode: 1,
                max_fps: 60,
                stage: Some(1),
                frame_index: 8,
            },
        ];
        for event in events {
            let mut writer = Writer::new();
            event.encode(&mut writer).unwrap();
            let bytes = writer.finish();
            let mut reader = Reader::new(&bytes);
            let decoded = PresentTimingEvent::decode(&mut reader).unwrap();
            reader.finish().unwrap();
            assert_eq!(decoded, event);
        }
    }
}
