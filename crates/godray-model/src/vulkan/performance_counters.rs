use std::ffi::c_void;

pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_PERFORMANCE_COUNTERS_BY_REGION_FEATURES_ARM: i32 =
    1_000_605_000;
pub const STRUCTURE_TYPE_PHYSICAL_DEVICE_PERFORMANCE_COUNTERS_BY_REGION_PROPERTIES_ARM: i32 =
    1_000_605_001;
pub const STRUCTURE_TYPE_PERFORMANCE_COUNTER_ARM: i32 = 1_000_605_002;
pub const STRUCTURE_TYPE_PERFORMANCE_COUNTER_DESCRIPTION_ARM: i32 = 1_000_605_003;
pub const STRUCTURE_TYPE_RENDER_PASS_PERFORMANCE_COUNTERS_BY_REGION_BEGIN_INFO_ARM: i32 =
    1_000_605_004;

#[repr(C)]
pub struct RenderPassPerformanceCountersByRegionBeginInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub counter_address_count: u32,
    pub p_counter_addresses: *const u64,
    pub serialize_regions: u32,
    pub counter_index_count: u32,
    pub p_counter_indices: *const u32,
}
