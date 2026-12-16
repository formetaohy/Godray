use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::codec::{get_vec, put_vec};
use crate::error::{Error, Result};

pub const EVENT_QUEUE_SIZE: u32 = 0;
pub const EVENT_TIMING_PROPERTIES: u32 = 1;
pub const EVENT_TIME_DOMAINS: u32 = 2;
pub const EVENT_PAST_TIMINGS: u32 = 3;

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
}

impl PresentTimingEvent {
    pub fn swapchain(&self) -> ObjectId {
        match self {
            Self::QueueSize { swapchain, .. }
            | Self::TimingProperties { swapchain, .. }
            | Self::TimeDomains { swapchain, .. }
            | Self::PastTimings { swapchain, .. } => *swapchain,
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
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u32()?;
        let swapchain = ObjectId::from_raw(reader.u32()?);
        let result = reader.i32()?;
        match tag {
            EVENT_QUEUE_SIZE => Ok(Self::QueueSize {
                swapchain,
                result,
                size: reader.u32()?,
            }),
            EVENT_TIMING_PROPERTIES => Ok(Self::TimingProperties {
                swapchain,
                result,
                counter: crate::codec::get_option_u64(reader)?,
                refresh_duration: crate::codec::get_option_u64(reader)?,
                refresh_interval: crate::codec::get_option_u64(reader)?,
            }),
            EVENT_TIME_DOMAINS => Ok(Self::TimeDomains {
                swapchain,
                result,
                counter: crate::codec::get_option_u64(reader)?,
                domains: get_vec(reader, TimeDomainEntry::decode)?,
            }),
            EVENT_PAST_TIMINGS => Ok(Self::PastTimings {
                swapchain,
                result,
                timing_properties_counter: reader.u64()?,
                time_domains_counter: reader.u64()?,
                timings: get_vec(reader, PastPresentationTiming::decode)?,
            }),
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
