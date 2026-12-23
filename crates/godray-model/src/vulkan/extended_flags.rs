use std::ffi::c_void;

pub const IMAGE_CREATE_FLAGS_2_CREATE_INFO_KHR: i32 = 1_000_668_001;
pub const IMAGE_USAGE_FLAGS_2_CREATE_INFO_KHR: i32 = 1_000_668_002;
pub const IMAGE_VIEW_USAGE_2_CREATE_INFO_KHR: i32 = 1_000_668_003;
pub const PHYSICAL_DEVICE_EXTENDED_FLAGS_FEATURES_KHR: i32 = 1_000_668_004;
pub const IMAGE_STENCIL_USAGE_2_CREATE_INFO_KHR: i32 = 1_000_668_005;

#[repr(C)]
pub struct ImageCreateFlags2CreateInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u64,
}

#[repr(C)]
pub struct ImageUsageFlags2CreateInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub usage: u64,
}

#[repr(C)]
pub struct ImageViewUsage2CreateInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub usage: u64,
}

#[repr(C)]
pub struct ImageStencilUsage2CreateInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub stencil_usage: u64,
}
