use std::ffi::c_void;

use ash::vk;

pub const STRUCTURE_TYPE_DEVICE_MEMORY_COPY: i32 = 1_000_318_000;
pub const STRUCTURE_TYPE_BEGIN_CUSTOM_RESOLVE_INFO_EXT: i32 = 1_000_628_001;
pub const STRUCTURE_TYPE_CUSTOM_RESOLVE_CREATE_INFO_EXT: i32 = 1_000_628_002;
pub const STRUCTURE_TYPE_COPY_DEVICE_MEMORY_INFO: i32 = 1_000_318_001;
pub const STRUCTURE_TYPE_DEVICE_MEMORY_IMAGE_COPY: i32 = 1_000_318_002;
pub const STRUCTURE_TYPE_COPY_DEVICE_MEMORY_IMAGE_INFO: i32 = 1_000_318_003;
pub const STRUCTURE_TYPE_BIND_INDEX_BUFFER_3_INFO_KHR: i32 = 1_000_318_007;
pub const STRUCTURE_TYPE_BIND_VERTEX_BUFFER_3_INFO_KHR: i32 = 1_000_318_008;
pub const STRUCTURE_TYPE_DRAW_INDIRECT_2_INFO_KHR: i32 = 1_000_318_009;
pub const STRUCTURE_TYPE_DRAW_INDIRECT_COUNT_2_INFO_KHR: i32 = 1_000_318_010;
pub const STRUCTURE_TYPE_DISPATCH_INDIRECT_2_INFO_KHR: i32 = 1_000_318_011;
pub const STRUCTURE_TYPE_CONDITIONAL_RENDERING_BEGIN_INFO_2_EXT: i32 = 1_000_318_012;
pub const STRUCTURE_TYPE_BIND_TRANSFORM_FEEDBACK_BUFFER_2_INFO_EXT: i32 = 1_000_318_013;
pub const STRUCTURE_TYPE_MEMORY_MARKER_INFO_AMD: i32 = 1_000_318_014;
pub const STRUCTURE_TYPE_PIPELINE_VIEWPORT_DEPTH_CLAMP_CONTROL_CREATE_INFO: i32 = 1_000_582_001;
pub const STRUCTURE_TYPE_CONVERT_COOPERATIVE_VECTOR_MATRIX_INFO: i32 = 1_000_491_004;
pub const STRUCTURE_TYPE_RENDER_PASS_TILE_SHADING_CREATE_INFO_QCOM: i32 = 1_000_309_002;
pub const STRUCTURE_TYPE_PER_TILE_BEGIN_INFO_QCOM: i32 = 1_000_309_003;
pub const STRUCTURE_TYPE_PER_TILE_END_INFO_QCOM: i32 = 1_000_309_004;
pub const STRUCTURE_TYPE_DISPATCH_TILE_INFO_QCOM: i32 = 1_000_309_005;
pub const STRUCTURE_TYPE_TILE_MEMORY_BIND_INFO_QCOM: i32 = 1_000_547_003;
pub const STRUCTURE_TYPE_SUBPASS_SHADING_PIPELINE_CREATE_INFO_HUAWEI: i32 = 1_000_369_000;
pub const STRUCTURE_TYPE_RENDER_PASS_FRAGMENT_DENSITY_MAP_OFFSET_END_INFO_EXT: i32 = 1_000_425_002;
pub const STRUCTURE_TYPE_RENDERING_END_INFO_KHR: i32 = 1_000_619_003;
pub const STRUCTURE_TYPE_MULTISAMPLED_RENDER_TO_SINGLE_SAMPLED_INFO_EXT: i32 = 1_000_376_002;

#[repr(C)]
pub struct MultisampledRenderToSingleSampledInfoExt {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub enable: u32,
    pub rasterization_samples: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DepthClampRange {
    pub min: f32,
    pub max: f32,
}

#[repr(C)]
pub struct PipelineViewportDepthClampControlCreateInfo {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub depth_clamp_mode: i32,
    pub p_depth_clamp_range: *const DepthClampRange,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DeviceAddressRange {
    pub address: vk::DeviceAddress,
    pub size: vk::DeviceSize,
}

#[repr(C)]
pub struct AccelerationStructureCreateInfo2 {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub create_flags: vk::AccelerationStructureCreateFlagsKHR,
    pub address_range: DeviceAddressRange,
    pub address_flags: u32,
    pub ty: vk::AccelerationStructureTypeKHR,
}

pub type FnCreateAccelerationStructure2 = unsafe extern "system" fn(
    vk::Device,
    *const AccelerationStructureCreateInfo2,
    *const vk::AllocationCallbacks<'_>,
    *mut vk::AccelerationStructureKHR,
) -> vk::Result;

#[repr(C)]
pub struct AccelerationStructureGeometryMicromapDataKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub usage_counts_count: u32,
    pub p_usage_counts: *const vk::MicromapUsageEXT,
    pub pp_usage_counts: *const *const vk::MicromapUsageEXT,
    pub data: vk::DeviceAddress,
    pub triangle_array: vk::DeviceAddress,
    pub triangle_array_stride: vk::DeviceSize,
}

#[repr(C)]
pub struct AccelerationStructureTrianglesOpacityMicromapKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub index_type: i32,
    pub index_buffer: vk::DeviceAddress,
    pub index_stride: vk::DeviceSize,
    pub base_triangle: u32,
    pub micromap: vk::AccelerationStructureKHR,
}

#[repr(C)]
pub struct AccelerationStructureGeometrySpheresDataNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub vertex_format: i32,
    pub vertex_data: vk::DeviceAddress,
    pub vertex_stride: vk::DeviceSize,
    pub radius_format: i32,
    pub radius_data: vk::DeviceAddress,
    pub radius_stride: vk::DeviceSize,
    pub index_type: i32,
    pub index_data: vk::DeviceAddress,
    pub index_stride: vk::DeviceSize,
}

#[repr(C)]
pub struct AccelerationStructureDenseGeometryFormatTrianglesDataAmdx {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub compressed_data: vk::DeviceAddress,
    pub data_size: vk::DeviceSize,
    pub num_triangles: u32,
    pub num_vertices: u32,
    pub max_primitive_index: u32,
    pub max_geometry_index: u32,
    pub format: i32,
}

#[repr(C)]
pub struct AccelerationStructureGeometryLinearSweptSpheresDataNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub vertex_format: i32,
    pub vertex_data: vk::DeviceAddress,
    pub vertex_stride: vk::DeviceSize,
    pub radius_format: i32,
    pub radius_data: vk::DeviceAddress,
    pub radius_stride: vk::DeviceSize,
    pub index_type: i32,
    pub index_data: vk::DeviceAddress,
    pub index_stride: vk::DeviceSize,
    pub indexing_mode: i32,
    pub end_caps_mode: i32,
}

#[repr(C)]
pub struct DeviceMemoryCopy {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub src_range: DeviceAddressRange,
    pub src_flags: u32,
    pub dst_range: DeviceAddressRange,
    pub dst_flags: u32,
}

#[repr(C)]
pub struct CopyDeviceMemoryInfo {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub region_count: u32,
    pub p_regions: *const DeviceMemoryCopy,
}

#[repr(C)]
pub struct DeviceMemoryImageCopy {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub address_range: DeviceAddressRange,
    pub address_flags: u32,
    pub address_row_length: u32,
    pub address_image_height: u32,
    pub image_subresource: vk::ImageSubresourceLayers,
    pub image_layout: vk::ImageLayout,
    pub image_offset: vk::Offset3D,
    pub image_extent: vk::Extent3D,
}

#[repr(C)]
pub struct CopyDeviceMemoryImageInfo {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub image: vk::Image,
    pub region_count: u32,
    pub p_regions: *const DeviceMemoryImageCopy,
}

#[repr(C)]
pub struct MemoryMarkerInfoAmd {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub stage: vk::PipelineStageFlags2,
    pub dst_range: DeviceAddressRange,
    pub dst_flags: u32,
    pub marker: u32,
}

pub type FnCmdCopyMemory =
    unsafe extern "system" fn(vk::CommandBuffer, *const CopyDeviceMemoryInfo);
pub type FnCmdCopyMemoryToImage =
    unsafe extern "system" fn(vk::CommandBuffer, *const CopyDeviceMemoryImageInfo);
pub type FnCmdCopyImageToMemory =
    unsafe extern "system" fn(vk::CommandBuffer, *const CopyDeviceMemoryImageInfo);
pub type FnCmdWriteMarkerToMemoryAmd =
    unsafe extern "system" fn(vk::CommandBuffer, *const MemoryMarkerInfoAmd);
pub type FnCmdSetDepthClampRange =
    unsafe extern "system" fn(vk::CommandBuffer, i32, *const DepthClampRange);

#[repr(C)]
pub struct BindIndexBuffer3Info {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub address_range: DeviceAddressRange,
    pub address_flags: u32,
    pub index_type: vk::IndexType,
}

#[repr(C)]
pub struct BindVertexBuffer3Info {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub set_stride: vk::Bool32,
    pub address_range: StridedDeviceAddressRange,
    pub address_flags: u32,
}

#[repr(C)]
pub struct BindTransformFeedbackBuffer2Info {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub address_range: DeviceAddressRange,
    pub address_flags: u32,
}

#[repr(C)]
pub struct DrawIndirect2Info {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub address_range: StridedDeviceAddressRange,
    pub address_flags: u32,
    pub draw_count: u32,
}

#[repr(C)]
pub struct DrawIndirectCount2Info {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub address_range: StridedDeviceAddressRange,
    pub address_flags: u32,
    pub count_address_range: DeviceAddressRange,
    pub count_address_flags: u32,
    pub max_draw_count: u32,
}

#[repr(C)]
pub struct DispatchIndirect2Info {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub address_range: DeviceAddressRange,
    pub address_flags: u32,
}

#[repr(C)]
pub struct ConditionalRenderingBeginInfo2 {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub address_range: DeviceAddressRange,
    pub address_flags: u32,
    pub flags: vk::ConditionalRenderingFlagsEXT,
}

pub type FnCmdBindIndexBuffer3 =
    unsafe extern "system" fn(vk::CommandBuffer, *const BindIndexBuffer3Info);
pub type FnCmdBindVertexBuffers3 =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const BindVertexBuffer3Info);
pub type FnCmdBindTransformFeedbackBuffers2 =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const BindTransformFeedbackBuffer2Info);
pub type FnCmdTransformFeedback2 =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const BindTransformFeedbackBuffer2Info);
pub type FnCmdDrawIndirectByteCount2 = unsafe extern "system" fn(
    vk::CommandBuffer,
    u32,
    u32,
    *const BindTransformFeedbackBuffer2Info,
    u32,
    u32,
);
pub type FnCmdCopyQueryPoolResultsToMemory = unsafe extern "system" fn(
    vk::CommandBuffer,
    vk::QueryPool,
    u32,
    u32,
    *const StridedDeviceAddressRange,
    u32,
    vk::QueryResultFlags,
);
pub type FnCmdDispatchIndirect2 =
    unsafe extern "system" fn(vk::CommandBuffer, *const DispatchIndirect2Info);
pub type FnCmdDrawIndirect2 =
    unsafe extern "system" fn(vk::CommandBuffer, *const DrawIndirect2Info);
pub type FnCmdDrawIndirectCount2 =
    unsafe extern "system" fn(vk::CommandBuffer, *const DrawIndirectCount2Info);
pub type FnCmdFillMemory =
    unsafe extern "system" fn(vk::CommandBuffer, *const DeviceAddressRange, u32, u32);
pub type FnCmdUpdateMemory = unsafe extern "system" fn(
    vk::CommandBuffer,
    *const DeviceAddressRange,
    u32,
    vk::DeviceSize,
    *const c_void,
);
pub type FnCmdBeginConditionalRendering2 =
    unsafe extern "system" fn(vk::CommandBuffer, *const ConditionalRenderingBeginInfo2);

#[repr(C)]
pub struct BeginCustomResolveInfoExt {
    pub s_type: i32,
    pub p_next: *const c_void,
}

#[repr(C)]
pub struct CustomResolveCreateInfoExt {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub custom_resolve: vk::Bool32,
    pub color_attachment_count: u32,
    pub p_color_attachment_formats: *const vk::Format,
    pub depth_attachment_format: vk::Format,
    pub stencil_attachment_format: vk::Format,
}

pub type FnCmdBeginCustomResolve =
    unsafe extern "system" fn(vk::CommandBuffer, *const BeginCustomResolveInfoExt);

#[repr(C)]
pub struct ConvertCooperativeVectorMatrixInfo {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub src_size: usize,
    pub src_data: u64,
    pub p_dst_size: *mut usize,
    pub dst_data: u64,
    pub src_component_type: i32,
    pub dst_component_type: i32,
    pub num_rows: u32,
    pub num_columns: u32,
    pub src_layout: i32,
    pub src_stride: usize,
    pub dst_layout: i32,
    pub dst_stride: usize,
}

pub type FnCmdConvertCooperativeVectorMatrix =
    unsafe extern "system" fn(vk::CommandBuffer, u32, *const ConvertCooperativeVectorMatrixInfo);

#[repr(C)]
pub struct RenderPassTileShadingCreateInfoQcom {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u32,
    pub apron: vk::Extent2D,
}

#[repr(C)]
pub struct SubpassShadingPipelineCreateInfoHuawei {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub render_pass: vk::RenderPass,
    pub subpass: u32,
}

#[repr(C)]
pub struct PerTileBeginInfoQcom {
    pub s_type: i32,
    pub p_next: *const c_void,
}

#[repr(C)]
pub struct PerTileEndInfoQcom {
    pub s_type: i32,
    pub p_next: *const c_void,
}

#[repr(C)]
pub struct DispatchTileInfoQcom {
    pub s_type: i32,
    pub p_next: *const c_void,
}

#[repr(C)]
pub struct TileMemoryBindInfoQcom {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub memory: vk::DeviceMemory,
}

#[repr(C)]
pub struct RenderPassFragmentDensityMapOffsetEndInfoExt {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub fragment_density_offset_count: u32,
    pub p_fragment_density_offsets: *const vk::Offset2D,
}

#[repr(C)]
pub struct RenderingEndInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
}

pub type FnCmdSetCheckpointNv = unsafe extern "system" fn(vk::CommandBuffer, *const c_void);
pub type FnCmdBindInvocationMaskHuawei =
    unsafe extern "system" fn(vk::CommandBuffer, vk::ImageView, vk::ImageLayout);
pub type FnCmdDrawClusterHuawei = unsafe extern "system" fn(vk::CommandBuffer, u32, u32, u32);
pub type FnCmdDrawClusterIndirectHuawei =
    unsafe extern "system" fn(vk::CommandBuffer, vk::Buffer, vk::DeviceSize);
pub type FnCmdSimple = unsafe extern "system" fn(vk::CommandBuffer);
pub type FnCmdPerTileBeginQcom =
    unsafe extern "system" fn(vk::CommandBuffer, *const PerTileBeginInfoQcom);
pub type FnCmdPerTileEndQcom =
    unsafe extern "system" fn(vk::CommandBuffer, *const PerTileEndInfoQcom);
pub type FnCmdDispatchTileQcom =
    unsafe extern "system" fn(vk::CommandBuffer, *const DispatchTileInfoQcom);
pub type FnCmdBindTileMemoryQcom =
    unsafe extern "system" fn(vk::CommandBuffer, *const TileMemoryBindInfoQcom);

pub const STRUCTURE_TYPE_COPY_MEMORY_INDIRECT_INFO_KHR: i32 = 1_000_549_002;
pub const STRUCTURE_TYPE_COPY_MEMORY_TO_IMAGE_INDIRECT_INFO_KHR: i32 = 1_000_549_003;
pub const STRUCTURE_TYPE_DECOMPRESS_MEMORY_INFO_EXT: i32 = 1_000_550_002;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CopyMemoryIndirectInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub src_copy_flags: u32,
    pub dst_copy_flags: u32,
    pub copy_count: u32,
    pub copy_address_range: StridedDeviceAddressRange,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StridedDeviceAddressRange {
    pub address: vk::DeviceAddress,
    pub size: vk::DeviceSize,
    pub stride: vk::DeviceSize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CopyMemoryToImageIndirectInfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub src_copy_flags: u32,
    pub copy_count: u32,
    pub copy_address_range: StridedDeviceAddressRange,
    pub dst_image: vk::Image,
    pub dst_image_layout: vk::ImageLayout,
    pub p_image_subresources: *const vk::ImageSubresourceLayers,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DecompressMemoryRegionExt {
    pub src_address: vk::DeviceAddress,
    pub dst_address: vk::DeviceAddress,
    pub compressed_size: vk::DeviceSize,
    pub decompressed_size: vk::DeviceSize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DecompressMemoryRegionNv {
    pub src_address: vk::DeviceAddress,
    pub dst_address: vk::DeviceAddress,
    pub compressed_size: vk::DeviceSize,
    pub decompressed_size: vk::DeviceSize,
    pub decompression_method: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DecompressMemoryInfoExt {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub decompression_method: u64,
    pub region_count: u32,
    pub p_regions: *const DecompressMemoryRegionExt,
}

pub type FnCmdCopyMemoryIndirectKhr =
    unsafe extern "system" fn(vk::CommandBuffer, *const CopyMemoryIndirectInfoKhr);
pub type FnCmdCopyMemoryIndirectNv =
    unsafe extern "system" fn(vk::CommandBuffer, vk::DeviceAddress, u32, u32);
pub type FnCmdCopyMemoryToImageIndirectKhr =
    unsafe extern "system" fn(vk::CommandBuffer, *const CopyMemoryToImageIndirectInfoKhr);
pub type FnCmdCopyMemoryToImageIndirectNv = unsafe extern "system" fn(
    vk::CommandBuffer,
    vk::DeviceAddress,
    u32,
    u32,
    vk::Image,
    vk::ImageLayout,
    *const vk::ImageSubresourceLayers,
);
pub type FnCmdDecompressMemoryExt =
    unsafe extern "system" fn(vk::CommandBuffer, *const DecompressMemoryInfoExt);
pub type FnCmdDecompressMemoryIndirectCountExt = unsafe extern "system" fn(
    vk::CommandBuffer,
    u64,
    vk::DeviceAddress,
    vk::DeviceAddress,
    u32,
    u32,
);
pub type FnCmdDecompressMemoryNv =
    unsafe extern "system" fn(vk::CommandBuffer, u32, *const DecompressMemoryRegionNv);
pub type FnCmdDecompressMemoryIndirectCountNv =
    unsafe extern "system" fn(vk::CommandBuffer, vk::DeviceAddress, vk::DeviceAddress, u32);
pub type FnCmdSetPerformanceMarkerIntel = unsafe extern "system" fn(
    vk::CommandBuffer,
    *const crate::context::PerformanceMarkerInfoIntel,
) -> vk::Result;
pub type FnCmdSetPerformanceOverrideIntel = unsafe extern "system" fn(
    vk::CommandBuffer,
    *const crate::context::PerformanceOverrideInfoIntel,
) -> vk::Result;
pub type FnCmdSetPerformanceStreamMarkerIntel = unsafe extern "system" fn(
    vk::CommandBuffer,
    *const crate::context::PerformanceStreamMarkerInfoIntel,
) -> vk::Result;

const _: () = {
    assert!(std::mem::size_of::<BindIndexBuffer3Info>() == 40);
    assert!(std::mem::size_of::<BindVertexBuffer3Info>() == 56);
    assert!(std::mem::size_of::<BindTransformFeedbackBuffer2Info>() == 40);
    assert!(std::mem::size_of::<DrawIndirect2Info>() == 48);
    assert!(std::mem::size_of::<DrawIndirectCount2Info>() == 72);
    assert!(std::mem::size_of::<DispatchIndirect2Info>() == 40);
    assert!(std::mem::size_of::<ConditionalRenderingBeginInfo2>() == 40);
    assert!(std::mem::size_of::<CopyMemoryIndirectInfoKhr>() == 56);
    assert!(std::mem::size_of::<CopyMemoryToImageIndirectInfoKhr>() == 72);
    assert!(std::mem::size_of::<DecompressMemoryRegionExt>() == 32);
    assert!(std::mem::size_of::<DecompressMemoryRegionNv>() == 40);
    assert!(std::mem::size_of::<DecompressMemoryInfoExt>() == 40);
};

pub const STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_CLUSTERS_BOTTOM_LEVEL_INPUT_NV: i32 =
    1_000_569_002;
pub const STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_TRIANGLE_CLUSTER_INPUT_NV: i32 =
    1_000_569_003;
pub const STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_MOVE_OBJECTS_INPUT_NV: i32 = 1_000_569_004;
pub const STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_INPUT_INFO_NV: i32 = 1_000_569_005;
pub const STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_COMMANDS_INFO_NV: i32 = 1_000_569_006;
pub const STRUCTURE_TYPE_RAY_TRACING_PIPELINE_CLUSTER_ACCELERATION_STRUCTURE_CREATE_INFO_NV: i32 =
    1_000_569_007;
pub const STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET_PARTITIONED_ACCELERATION_STRUCTURE_NV: i32 =
    1_000_570_002;
pub const STRUCTURE_TYPE_PARTITIONED_ACCELERATION_STRUCTURE_INSTANCES_INPUT_NV: i32 = 1_000_570_003;
pub const STRUCTURE_TYPE_BUILD_PARTITIONED_ACCELERATION_STRUCTURE_INFO_NV: i32 = 1_000_570_004;
pub const STRUCTURE_TYPE_PARTITIONED_ACCELERATION_STRUCTURE_FLAGS_NV: i32 = 1_000_570_005;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct StridedDeviceAddressRegion {
    pub device_address: u64,
    pub stride: u64,
    pub size: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ClusterAccelerationStructureClustersBottomLevelInputNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub max_total_cluster_count: u32,
    pub max_cluster_count_per_acceleration_structure: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ClusterAccelerationStructureTriangleClusterInputNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub vertex_format: i32,
    pub max_geometry_index_value: u32,
    pub max_cluster_unique_geometry_count: u32,
    pub max_cluster_triangle_count: u32,
    pub max_cluster_vertex_count: u32,
    pub max_total_triangle_count: u32,
    pub max_total_vertex_count: u32,
    pub min_position_truncate_bit_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ClusterAccelerationStructureMoveObjectsInputNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub ty: i32,
    pub no_move_overlap: u32,
    pub max_moved_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union ClusterAccelerationStructureOpInputNv {
    pub p_clusters_bottom_level: *const ClusterAccelerationStructureClustersBottomLevelInputNv,
    pub p_triangle_clusters: *const ClusterAccelerationStructureTriangleClusterInputNv,
    pub p_move_objects: *const ClusterAccelerationStructureMoveObjectsInputNv,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClusterAccelerationStructureInputInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub max_acceleration_structure_count: u32,
    pub flags: u32,
    pub op_type: i32,
    pub op_mode: i32,
    pub op_input: ClusterAccelerationStructureOpInputNv,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClusterAccelerationStructureCommandsInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub input: ClusterAccelerationStructureInputInfoNv,
    pub dst_implicit_data: u64,
    pub scratch_data: u64,
    pub dst_addresses_array: StridedDeviceAddressRegion,
    pub dst_sizes_array: StridedDeviceAddressRegion,
    pub src_infos_array: StridedDeviceAddressRegion,
    pub src_infos_count: u64,
    pub address_resolution_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct WriteDescriptorSetPartitionedAccelerationStructureNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub acceleration_structure_count: u32,
    pub p_acceleration_structures: *const u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PartitionedAccelerationStructureFlagsNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub enable_partition_translation: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PartitionedAccelerationStructureInstancesInputNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u32,
    pub instance_count: u32,
    pub max_instance_per_partition_count: u32,
    pub partition_count: u32,
    pub max_instance_in_global_partition_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct BuildPartitionedAccelerationStructureInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub input: PartitionedAccelerationStructureInstancesInputNv,
    pub src_acceleration_structure_data: u64,
    pub dst_acceleration_structure_data: u64,
    pub scratch_data: u64,
    pub src_infos: u64,
    pub src_infos_count: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RayTracingPipelineClusterAccelerationStructureCreateInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub allow_cluster_acceleration_structure: u32,
}

pub type FnCmdBuildClusterAccelerationStructureIndirectNv =
    unsafe extern "system" fn(vk::CommandBuffer, *const ClusterAccelerationStructureCommandsInfoNv);
pub type FnCmdBuildPartitionedAccelerationStructuresNv = unsafe extern "system" fn(
    vk::CommandBuffer,
    *const BuildPartitionedAccelerationStructureInfoNv,
);
