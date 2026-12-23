use std::ffi::c_void;

pub const STRUCTURE_TYPE_TENSOR_CREATE_INFO_ARM: i32 = 1_000_460_000;
pub const STRUCTURE_TYPE_TENSOR_VIEW_CREATE_INFO_ARM: i32 = 1_000_460_001;
pub const STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM: i32 = 1_000_460_006;
pub const STRUCTURE_TYPE_BIND_TENSOR_MEMORY_INFO_ARM: i32 = 1_000_460_002;
pub const STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET_TENSOR_ARM: i32 = 1_000_460_003;
pub const STRUCTURE_TYPE_TENSOR_MEMORY_REQUIREMENTS_INFO_ARM: i32 = 1_000_460_007;
pub const STRUCTURE_TYPE_TENSOR_MEMORY_BARRIER_ARM: i32 = 1_000_460_008;
pub const STRUCTURE_TYPE_DEVICE_TENSOR_MEMORY_REQUIREMENTS_ARM: i32 = 1_000_460_010;
pub const STRUCTURE_TYPE_COPY_TENSOR_INFO_ARM: i32 = 1_000_460_011;
pub const STRUCTURE_TYPE_TENSOR_COPY_ARM: i32 = 1_000_460_012;
pub const STRUCTURE_TYPE_TENSOR_DEPENDENCY_INFO_ARM: i32 = 1_000_460_013;
pub const STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO_TENSOR_ARM: i32 = 1_000_460_014;
pub const STRUCTURE_TYPE_EXTERNAL_MEMORY_TENSOR_CREATE_INFO_ARM: i32 = 1_000_460_017;
pub const STRUCTURE_TYPE_DESCRIPTOR_GET_TENSOR_INFO_ARM: i32 = 1_000_460_020;
pub const STRUCTURE_TYPE_TENSOR_EXPLICIT_TILING_FORMAT_PROPERTIES_ARM: i32 = 1_000_565_000;
pub const STRUCTURE_TYPE_TENSOR_ROLLING_BACKING_CREATE_INFO_ARM: i32 = 1_000_565_001;

pub const DESCRIPTOR_TYPE_TENSOR_ARM: i32 = 1_000_460_000;
pub const TENSOR_USAGE_TRANSFER_SRC_ARM: u64 = 0x4;
pub const TENSOR_TILING_OPTIMAL_ARM: u32 = 0;
pub const TENSOR_TILING_LINEAR_ARM: u32 = 1;
pub const TENSOR_TILING_BRICK_16_WIDE_ARM: u32 = 1_000_565_000;
pub const TENSOR_TILING_BRICK_8_WIDE_ARM: u32 = 1_000_565_001;
pub const TENSOR_TILING_BRICK_4_WIDE_ARM: u32 = 1_000_565_002;
pub const TENSOR_TILING_BLOCK_U_INTERLEAVED_ARM: u32 = 1_000_565_003;
pub const TENSOR_TILING_BLOCK_U_INTERLEAVED_64K_ARM: u32 = 1_000_565_004;
pub const MAX_TENSOR_ROLLING_BACKING_WRAPS_ARM: usize = 4;

#[repr(C)]
pub struct TensorDescriptionArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub tiling: i32,
    pub format: i32,
    pub dimension_count: u32,
    pub p_dimensions: *const i64,
    pub p_strides: *const i64,
    pub usage: u64,
}

#[repr(C)]
pub struct TensorCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u64,
    pub p_description: *const TensorDescriptionArm,
    pub sharing_mode: i32,
    pub queue_family_index_count: u32,
    pub p_queue_family_indices: *const u32,
}

#[repr(C)]
pub struct ExternalMemoryTensorCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub handle_types: u32,
}

#[repr(C)]
pub struct TensorRollingBackingCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub wraps: [u32; MAX_TENSOR_ROLLING_BACKING_WRAPS_ARM],
}

#[repr(C)]
pub struct TensorViewCreateInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u64,
    pub tensor: u64,
    pub format: i32,
}

#[repr(C)]
pub struct BindTensorMemoryInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub tensor: u64,
    pub memory: u64,
    pub memory_offset: u64,
}

#[repr(C)]
pub struct TensorMemoryRequirementsInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub tensor: u64,
}

#[repr(C)]
pub struct TensorCopyArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub dimension_count: u32,
    pub p_src_offset: *const u64,
    pub p_dst_offset: *const u64,
    pub p_extent: *const u64,
}

#[repr(C)]
pub struct CopyTensorInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub src_tensor: u64,
    pub dst_tensor: u64,
    pub region_count: u32,
    pub p_regions: *const TensorCopyArm,
}

#[repr(C)]
pub struct WriteDescriptorSetTensorArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub tensor_view_count: u32,
    pub p_tensor_views: *const u64,
}

#[repr(C)]
pub struct TensorMemoryBarrierArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub src_stage_mask: u64,
    pub src_access_mask: u64,
    pub dst_stage_mask: u64,
    pub dst_access_mask: u64,
    pub src_queue_family_index: u32,
    pub dst_queue_family_index: u32,
    pub tensor: u64,
}

#[repr(C)]
pub struct TensorDependencyInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub tensor_memory_barrier_count: u32,
    pub p_tensor_memory_barriers: *const TensorMemoryBarrierArm,
}

#[repr(C)]
pub struct MemoryDedicatedAllocateInfoTensorArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub tensor: u64,
}

#[repr(C)]
pub struct DescriptorGetTensorInfoArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub tensor_view: u64,
}
