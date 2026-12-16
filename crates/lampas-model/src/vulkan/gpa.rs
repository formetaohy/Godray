use std::ffi::c_void;

use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::codec::{get_option_u32, get_vec, put_option_u32, put_vec};
use crate::error::{Error, Result};

pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_GPA_FEATURES_AMD: i32 = 1_000_133_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_GPA_PROPERTIES_AMD: i32 = 1_000_133_001;
pub const STRUCTURE_TYPE_GPA_SAMPLE_BEGIN_INFO_AMD: i32 = 1_000_133_002;
pub const STRUCTURE_TYPE_GPA_SESSION_CREATE_INFO_AMD: i32 = 1_000_133_003;
pub const STRUCTURE_TYPE_GPA_DEVICE_CLOCK_MODE_INFO_AMD: i32 = 1_000_133_004;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_GPA_PROPERTIES_2_AMD: i32 = 1_000_133_005;
pub const STRUCTURE_TYPE_GPA_DEVICE_GET_CLOCK_INFO_AMD: i32 = 1_000_133_006;

pub const GPA_SAMPLE_TYPE_CUMULATIVE_AMD: u32 = 0;
pub const GPA_SAMPLE_TYPE_TRACE_AMD: u32 = 1;
pub const GPA_SAMPLE_TYPE_TIMING_AMD: u32 = 2;

pub const GPA_DEVICE_CLOCK_MODE_DEFAULT_AMD: u32 = 0;
pub const GPA_DEVICE_CLOCK_MODE_QUERY_AMD: u32 = 1;
pub const GPA_DEVICE_CLOCK_MODE_PROFILING_AMD: u32 = 2;
pub const GPA_DEVICE_CLOCK_MODE_MIN_MEMORY_AMD: u32 = 3;
pub const GPA_DEVICE_CLOCK_MODE_MIN_ENGINE_AMD: u32 = 4;
pub const GPA_DEVICE_CLOCK_MODE_PEAK_AMD: u32 = 5;

pub const MAX_GPA_PERF_COUNTERS: usize = 1 << 16;
pub const MAX_GPA_RESULT_BYTES: usize = 64 << 20;

pub type GpaSessionAmd = u64;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GpaPerfCounterAmd {
    pub block_type: i32,
    pub block_instance: u32,
    pub event_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GpaSampleBeginInfoAmd {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub sample_type: i32,
    pub sample_internal_operations: u32,
    pub cache_flush_on_counter_collection: u32,
    pub sq_shader_mask_enable: u32,
    pub sq_shader_mask: u32,
    pub perf_counter_count: u32,
    pub p_perf_counters: *const GpaPerfCounterAmd,
    pub streaming_perf_trace_sample_interval: u32,
    pub perf_counter_device_memory_limit: u64,
    pub sq_thread_trace_enable: u32,
    pub sq_thread_trace_suppress_instruction_tokens: u32,
    pub sq_thread_trace_device_memory_limit: u64,
    pub timing_pre_sample: u32,
    pub timing_post_sample: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GpaDeviceClockModeInfoAmd {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub clock_mode: i32,
    pub memory_clock_ratio_to_peak: f32,
    pub engine_clock_ratio_to_peak: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GpaDeviceGetClockInfoAmd {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub memory_clock_ratio_to_peak: f32,
    pub engine_clock_ratio_to_peak: f32,
    pub memory_clock_frequency: u32,
    pub engine_clock_frequency: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GpaSessionCreateInfoAmd {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub secondary_copy_source: GpaSessionAmd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct GpaPerfCounter {
    pub block_type: u32,
    pub block_instance: u32,
    pub event_id: u32,
}

impl GpaPerfCounter {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.block_type);
        writer.u32(self.block_instance);
        writer.u32(self.event_id);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            block_type: reader.u32()?,
            block_instance: reader.u32()?,
            event_id: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpaSampleBeginInfo {
    pub sample_type: u32,
    pub sample_internal_operations: bool,
    pub cache_flush_on_counter_collection: bool,
    pub sq_shader_mask_enable: bool,
    pub sq_shader_mask: u32,
    pub perf_counters: Vec<GpaPerfCounter>,
    pub streaming_perf_trace_sample_interval: u32,
    pub perf_counter_device_memory_limit: u64,
    pub sq_thread_trace_enable: bool,
    pub sq_thread_trace_suppress_instruction_tokens: bool,
    pub sq_thread_trace_device_memory_limit: u64,
    pub timing_pre_sample: u32,
    pub timing_post_sample: u32,
}

impl GpaSampleBeginInfo {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        if self.perf_counters.len() > MAX_GPA_PERF_COUNTERS {
            return Err(Error::OutOfRange {
                kind: "GPA performance counter count",
                value: self.perf_counters.len() as u64,
                limit: MAX_GPA_PERF_COUNTERS as u64,
            });
        }
        writer.u32(self.sample_type);
        writer.bool(self.sample_internal_operations);
        writer.bool(self.cache_flush_on_counter_collection);
        writer.bool(self.sq_shader_mask_enable);
        writer.u32(self.sq_shader_mask);
        put_vec(writer, &self.perf_counters, |writer, counter| {
            counter.encode(writer);
            Ok(())
        })?;
        writer.u32(self.streaming_perf_trace_sample_interval);
        writer.u64(self.perf_counter_device_memory_limit);
        writer.bool(self.sq_thread_trace_enable);
        writer.bool(self.sq_thread_trace_suppress_instruction_tokens);
        writer.u64(self.sq_thread_trace_device_memory_limit);
        writer.u32(self.timing_pre_sample);
        writer.u32(self.timing_post_sample);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let sample_type = reader.u32()?;
        let sample_internal_operations = reader.bool()?;
        let cache_flush_on_counter_collection = reader.bool()?;
        let sq_shader_mask_enable = reader.bool()?;
        let sq_shader_mask = reader.u32()?;
        let perf_counters = get_vec(reader, GpaPerfCounter::decode)?;
        if perf_counters.len() > MAX_GPA_PERF_COUNTERS {
            return Err(Error::OutOfRange {
                kind: "GPA performance counter count",
                value: perf_counters.len() as u64,
                limit: MAX_GPA_PERF_COUNTERS as u64,
            });
        }
        Ok(Self {
            sample_type,
            sample_internal_operations,
            cache_flush_on_counter_collection,
            sq_shader_mask_enable,
            sq_shader_mask,
            perf_counters,
            streaming_perf_trace_sample_interval: reader.u32()?,
            perf_counter_device_memory_limit: reader.u64()?,
            sq_thread_trace_enable: reader.bool()?,
            sq_thread_trace_suppress_instruction_tokens: reader.bool()?,
            sq_thread_trace_device_memory_limit: reader.u64()?,
            timing_pre_sample: reader.u32()?,
            timing_post_sample: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpaSession {
    pub secondary_copy_source: Option<ObjectId>,
}

impl GpaSession {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_option_u32(writer, self.secondary_copy_source.map(|id| id.raw()));
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            secondary_copy_source: get_option_u32(reader)?.map(ObjectId::from_raw),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpaClockModeInfo {
    pub clock_mode: u32,
    pub memory_clock_ratio_to_peak: f32,
    pub engine_clock_ratio_to_peak: f32,
}

impl GpaClockModeInfo {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.clock_mode);
        writer.f32(self.memory_clock_ratio_to_peak);
        writer.f32(self.engine_clock_ratio_to_peak);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            clock_mode: reader.u32()?,
            memory_clock_ratio_to_peak: reader.f32()?,
            engine_clock_ratio_to_peak: reader.f32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpaDeviceClockInfo {
    pub memory_clock_ratio_to_peak: f32,
    pub engine_clock_ratio_to_peak: f32,
    pub memory_clock_frequency: u32,
    pub engine_clock_frequency: u32,
}

impl GpaDeviceClockInfo {
    pub fn encode(&self, writer: &mut Writer) {
        writer.f32(self.memory_clock_ratio_to_peak);
        writer.f32(self.engine_clock_ratio_to_peak);
        writer.u32(self.memory_clock_frequency);
        writer.u32(self.engine_clock_frequency);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            memory_clock_ratio_to_peak: reader.f32()?,
            engine_clock_ratio_to_peak: reader.f32()?,
            memory_clock_frequency: reader.u32()?,
            engine_clock_frequency: reader.u32()?,
        })
    }
}

pub const fn sample_type_name(value: u32) -> &'static str {
    match value {
        GPA_SAMPLE_TYPE_CUMULATIVE_AMD => "cumulative",
        GPA_SAMPLE_TYPE_TRACE_AMD => "trace",
        GPA_SAMPLE_TYPE_TIMING_AMD => "timing",
        _ => "unknown",
    }
}

pub const fn clock_mode_name(value: u32) -> &'static str {
    match value {
        GPA_DEVICE_CLOCK_MODE_DEFAULT_AMD => "default",
        GPA_DEVICE_CLOCK_MODE_QUERY_AMD => "query",
        GPA_DEVICE_CLOCK_MODE_PROFILING_AMD => "profiling",
        GPA_DEVICE_CLOCK_MODE_MIN_MEMORY_AMD => "min-memory",
        GPA_DEVICE_CLOCK_MODE_MIN_ENGINE_AMD => "min-engine",
        GPA_DEVICE_CLOCK_MODE_PEAK_AMD => "peak",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpa_raw_structures_match_the_vulkan_abi() {
        assert_eq!(size_of::<GpaPerfCounterAmd>(), 12);
        assert_eq!(align_of::<GpaPerfCounterAmd>(), 4);
        assert_eq!(size_of::<GpaSampleBeginInfoAmd>(), 88);
        assert_eq!(align_of::<GpaSampleBeginInfoAmd>(), 8);
        assert_eq!(std::mem::offset_of!(GpaSampleBeginInfoAmd, sample_type), 16);
        assert_eq!(
            std::mem::offset_of!(GpaSampleBeginInfoAmd, sq_shader_mask),
            32
        );
        assert_eq!(
            std::mem::offset_of!(GpaSampleBeginInfoAmd, perf_counter_count),
            36
        );
        assert_eq!(
            std::mem::offset_of!(GpaSampleBeginInfoAmd, p_perf_counters),
            40
        );
        assert_eq!(
            std::mem::offset_of!(GpaSampleBeginInfoAmd, streaming_perf_trace_sample_interval),
            48
        );
        assert_eq!(
            std::mem::offset_of!(GpaSampleBeginInfoAmd, perf_counter_device_memory_limit),
            56
        );
        assert_eq!(
            std::mem::offset_of!(GpaSampleBeginInfoAmd, sq_thread_trace_enable),
            64
        );
        assert_eq!(
            std::mem::offset_of!(GpaSampleBeginInfoAmd, timing_pre_sample),
            80
        );
        assert_eq!(
            std::mem::offset_of!(GpaSampleBeginInfoAmd, timing_post_sample),
            84
        );
        assert_eq!(size_of::<GpaDeviceClockModeInfoAmd>(), 32);
        assert_eq!(
            std::mem::offset_of!(GpaDeviceClockModeInfoAmd, clock_mode),
            16
        );
        assert_eq!(size_of::<GpaDeviceGetClockInfoAmd>(), 32);
        assert_eq!(
            std::mem::offset_of!(GpaDeviceGetClockInfoAmd, memory_clock_ratio_to_peak),
            16
        );
        assert_eq!(size_of::<GpaSessionCreateInfoAmd>(), 24);
        assert_eq!(
            std::mem::offset_of!(GpaSessionCreateInfoAmd, secondary_copy_source),
            16
        );
    }

    #[test]
    fn gpa_model_values_round_trip_and_reject_oversized_counter_lists() {
        let info = GpaSampleBeginInfo {
            sample_type: GPA_SAMPLE_TYPE_CUMULATIVE_AMD,
            sample_internal_operations: true,
            cache_flush_on_counter_collection: true,
            sq_shader_mask_enable: false,
            sq_shader_mask: 0x44,
            perf_counters: vec![
                GpaPerfCounter {
                    block_type: 22,
                    block_instance: 0,
                    event_id: 0,
                },
                GpaPerfCounter {
                    block_type: 5,
                    block_instance: 2,
                    event_id: 42,
                },
            ],
            streaming_perf_trace_sample_interval: 1024,
            perf_counter_device_memory_limit: 1 << 20,
            sq_thread_trace_enable: true,
            sq_thread_trace_suppress_instruction_tokens: false,
            sq_thread_trace_device_memory_limit: 2 << 20,
            timing_pre_sample: 0x100,
            timing_post_sample: 0x200,
        };
        let mut writer = Writer::new();
        info.encode(&mut writer).expect("encode sample info");
        let bytes = writer.finish();
        let mut reader = Reader::new(&bytes);
        assert_eq!(
            GpaSampleBeginInfo::decode(&mut reader).expect("decode sample info"),
            info
        );

        let oversized = GpaSampleBeginInfo {
            perf_counters: vec![GpaPerfCounter::default(); MAX_GPA_PERF_COUNTERS + 1],
            ..info
        };
        let mut writer = Writer::new();
        assert!(oversized.encode(&mut writer).is_err());
    }
}
