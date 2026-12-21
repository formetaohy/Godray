use ash::vk;

pub use crate::realm::Realm as Context;

pub const SAMPLER_CUSTOM_BORDER_COLOR_INDEX_CREATE_INFO_EXT: i32 = 1_000_135_011;
pub const BORDER_COLOR_FLOAT_CUSTOM_EXT: u32 = 1_000_287_003;
pub const BORDER_COLOR_INT_CUSTOM_EXT: u32 = 1_000_287_004;

#[repr(C)]
pub struct SamplerCustomBorderColorIndexCreateInfo {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub index: u32,
}

#[repr(C)]
pub struct ComputeOccupancyPriorityParameters {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub occupancy_priority: f32,
    pub occupancy_throttling: f32,
}

#[repr(C)]
pub struct DispatchParameters {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub work_group_batch_size: u32,
    pub max_queued_work_group_batches: u32,
    pub max_warps_per_shader_core: u32,
}

pub type FnCmdSetComputeOccupancyPriorityNv =
    unsafe extern "system" fn(vk::CommandBuffer, *const ComputeOccupancyPriorityParameters);
pub type FnCmdSetDispatchParametersArm =
    unsafe extern "system" fn(vk::CommandBuffer, *const DispatchParameters);

pub fn image_layout(raw: u32) -> vk::ImageLayout {
    match vk::ImageLayout::from_raw(raw as i32) {
        vk::ImageLayout::PRESENT_SRC_KHR | vk::ImageLayout::SHARED_PRESENT_KHR => {
            vk::ImageLayout::GENERAL
        }
        layout => layout,
    }
}

pub type FnCreateTensorArm = unsafe extern "system" fn(
    u64,
    *const lampas_model::vulkan::tensor::TensorCreateInfoArm,
    *const std::ffi::c_void,
    *mut u64,
) -> vk::Result;
pub type FnDestroyTensorArm = unsafe extern "system" fn(u64, u64, *const std::ffi::c_void);
pub type FnCreateTensorViewArm = unsafe extern "system" fn(
    u64,
    *const lampas_model::vulkan::tensor::TensorViewCreateInfoArm,
    *const std::ffi::c_void,
    *mut u64,
) -> vk::Result;
pub type FnDestroyTensorViewArm = unsafe extern "system" fn(u64, u64, *const std::ffi::c_void);
pub type FnGetTensorMemoryRequirementsArm = unsafe extern "system" fn(
    u64,
    *const lampas_model::vulkan::tensor::TensorMemoryRequirementsInfoArm,
    *mut vk::MemoryRequirements2<'static>,
);
pub type FnBindTensorMemoryArm = unsafe extern "system" fn(
    u64,
    u32,
    *const lampas_model::vulkan::tensor::BindTensorMemoryInfoArm,
) -> vk::Result;
pub type FnCmdCopyTensorArm = unsafe extern "system" fn(
    vk::CommandBuffer,
    *const lampas_model::vulkan::tensor::CopyTensorInfoArm,
);
pub type FnCreateDataGraphPipelinesArm = unsafe extern "system" fn(
    u64,
    vk::DeferredOperationKHR,
    vk::PipelineCache,
    u32,
    *const lampas_model::vulkan::data_graph::DataGraphPipelineCreateInfoArm,
    *const std::ffi::c_void,
    *mut vk::Pipeline,
) -> vk::Result;
pub type FnCreateDataGraphPipelineSessionArm = unsafe extern "system" fn(
    u64,
    *const lampas_model::vulkan::data_graph::DataGraphPipelineSessionCreateInfoArm,
    *const std::ffi::c_void,
    *mut u64,
) -> vk::Result;
pub type FnDestroyDataGraphPipelineSessionArm =
    unsafe extern "system" fn(u64, u64, *const std::ffi::c_void);
pub type FnGetDataGraphPipelineSessionMemoryRequirementsArm = unsafe extern "system" fn(
    u64,
    *const lampas_model::vulkan::data_graph::DataGraphPipelineSessionMemoryRequirementsInfoArm,
    *mut vk::MemoryRequirements2<'static>,
);
pub type FnBindDataGraphPipelineSessionMemoryArm = unsafe extern "system" fn(
    u64,
    u32,
    *const lampas_model::vulkan::data_graph::BindDataGraphPipelineSessionMemoryInfoArm,
) -> vk::Result;
pub type FnCmdDispatchDataGraphArm = unsafe extern "system" fn(
    vk::CommandBuffer,
    u64,
    *const lampas_model::vulkan::data_graph::DataGraphPipelineDispatchInfoArm,
);
pub type FnCreateExecutionGraphPipelinesAmdx = unsafe extern "system" fn(
    vk::Device,
    vk::PipelineCache,
    u32,
    *const lampas_model::vulkan::execution_graph::ExecutionGraphPipelineCreateInfoAmdx,
    *const std::ffi::c_void,
    *mut vk::Pipeline,
) -> vk::Result;
pub type FnGetExecutionGraphPipelineNodeIndexAmdx = unsafe extern "system" fn(
    vk::Device,
    vk::Pipeline,
    *const lampas_model::vulkan::execution_graph::PipelineShaderStageNodeCreateInfoAmdx,
    *mut u32,
) -> vk::Result;
pub type FnCmdInitializeGraphScratchMemoryAmdx =
    unsafe extern "system" fn(vk::CommandBuffer, vk::Pipeline, vk::DeviceAddress, vk::DeviceSize);
pub type FnCmdDispatchGraphAmdx = unsafe extern "system" fn(
    vk::CommandBuffer,
    vk::DeviceAddress,
    vk::DeviceSize,
    *const lampas_model::vulkan::execution_graph::DispatchGraphCountInfoAmdx,
);
pub type FnCmdDispatchGraphIndirectAmdx = FnCmdDispatchGraphAmdx;
pub type FnCmdDispatchGraphIndirectCountAmdx = unsafe extern "system" fn(
    vk::CommandBuffer,
    vk::DeviceAddress,
    vk::DeviceSize,
    vk::DeviceAddress,
);
pub type FnGetImageViewHandleNvx =
    unsafe extern "system" fn(vk::Device, *const vk::ImageViewHandleInfoNVX<'_>) -> u32;
pub type FnGetImageViewHandle64Nvx =
    unsafe extern "system" fn(vk::Device, *const vk::ImageViewHandleInfoNVX<'_>) -> u64;
pub type FnGetImageViewAddressNvx = unsafe extern "system" fn(
    vk::Device,
    vk::ImageView,
    *mut vk::ImageViewAddressPropertiesNVX<'_>,
) -> vk::Result;
pub type FnGetDeviceCombinedImageSamplerIndexNvx =
    unsafe extern "system" fn(vk::Device, u64, u64) -> u64;
pub type FnVideoCreateSession = unsafe extern "system" fn(
    vk::Device,
    *const std::ffi::c_void,
    *const std::ffi::c_void,
    *mut vk::VideoSessionKHR,
) -> vk::Result;
pub type FnVideoDestroySession =
    unsafe extern "system" fn(vk::Device, vk::VideoSessionKHR, *const std::ffi::c_void);
pub type FnVideoGetSessionMemoryRequirements = unsafe extern "system" fn(
    vk::Device,
    vk::VideoSessionKHR,
    *mut u32,
    *mut std::ffi::c_void,
) -> vk::Result;
pub type FnVideoBindSessionMemory = unsafe extern "system" fn(
    vk::Device,
    vk::VideoSessionKHR,
    u32,
    *const std::ffi::c_void,
) -> vk::Result;
pub type FnVideoCreateSessionParameters = unsafe extern "system" fn(
    vk::Device,
    *const std::ffi::c_void,
    *const std::ffi::c_void,
    *mut vk::VideoSessionParametersKHR,
) -> vk::Result;
pub type FnVideoUpdateSessionParameters = unsafe extern "system" fn(
    vk::Device,
    vk::VideoSessionParametersKHR,
    *const std::ffi::c_void,
) -> vk::Result;
pub type FnVideoDestroySessionParameters =
    unsafe extern "system" fn(vk::Device, vk::VideoSessionParametersKHR, *const std::ffi::c_void);
pub type FnVideoCmdBeginCoding =
    unsafe extern "system" fn(vk::CommandBuffer, *const std::ffi::c_void);
pub type FnVideoCmdControlCoding =
    unsafe extern "system" fn(vk::CommandBuffer, *const std::ffi::c_void);
pub type FnVideoCmdDecode = unsafe extern "system" fn(vk::CommandBuffer, *const std::ffi::c_void);
pub type FnVideoCmdEncode = unsafe extern "system" fn(vk::CommandBuffer, *const std::ffi::c_void);
pub type FnVideoCmdEndCoding =
    unsafe extern "system" fn(vk::CommandBuffer, *const std::ffi::c_void);
pub type FnCreateGpaSessionAmd = unsafe extern "system" fn(
    vk::Device,
    *const lampas_model::vulkan::gpa::GpaSessionCreateInfoAmd,
    *const std::ffi::c_void,
    *mut lampas_model::vulkan::gpa::GpaSessionAmd,
) -> vk::Result;
pub type FnDestroyGpaSessionAmd = unsafe extern "system" fn(
    vk::Device,
    lampas_model::vulkan::gpa::GpaSessionAmd,
    *const std::ffi::c_void,
);
pub type FnSetGpaDeviceClockModeAmd = unsafe extern "system" fn(
    vk::Device,
    *const lampas_model::vulkan::gpa::GpaDeviceClockModeInfoAmd,
) -> vk::Result;
pub type FnGetGpaDeviceClockInfoAmd = unsafe extern "system" fn(
    vk::Device,
    *mut lampas_model::vulkan::gpa::GpaDeviceGetClockInfoAmd,
) -> vk::Result;
pub type FnCmdBeginGpaSessionAmd = unsafe extern "system" fn(
    vk::CommandBuffer,
    lampas_model::vulkan::gpa::GpaSessionAmd,
) -> vk::Result;
pub type FnCmdEndGpaSessionAmd = FnCmdBeginGpaSessionAmd;
pub type FnCmdBeginGpaSampleAmd = unsafe extern "system" fn(
    vk::CommandBuffer,
    lampas_model::vulkan::gpa::GpaSessionAmd,
    *const lampas_model::vulkan::gpa::GpaSampleBeginInfoAmd,
    *mut u32,
) -> vk::Result;
pub type FnCmdEndGpaSampleAmd =
    unsafe extern "system" fn(vk::CommandBuffer, lampas_model::vulkan::gpa::GpaSessionAmd, u32);
pub type FnGetGpaSessionStatusAmd =
    unsafe extern "system" fn(vk::Device, lampas_model::vulkan::gpa::GpaSessionAmd) -> vk::Result;
pub type FnGetGpaSessionResultsAmd = unsafe extern "system" fn(
    vk::Device,
    lampas_model::vulkan::gpa::GpaSessionAmd,
    u32,
    *mut usize,
    *mut std::ffi::c_void,
) -> vk::Result;
pub type FnResetGpaSessionAmd =
    unsafe extern "system" fn(vk::Device, lampas_model::vulkan::gpa::GpaSessionAmd) -> vk::Result;
pub type FnCmdCopyGpaSessionResultsAmd =
    unsafe extern "system" fn(vk::CommandBuffer, lampas_model::vulkan::gpa::GpaSessionAmd);

pub type FnCmdEndRendering2 =
    unsafe extern "system" fn(vk::CommandBuffer, *const crate::address::RenderingEndInfoKhr);
pub type FnCmdNextSubpass2 = for<'a, 'b> unsafe extern "system" fn(
    vk::CommandBuffer,
    *const vk::SubpassBeginInfo<'a>,
    *const vk::SubpassEndInfo<'b>,
);
pub type FnCmdEndRenderPass2 =
    for<'a> unsafe extern "system" fn(vk::CommandBuffer, *const vk::SubpassEndInfo<'a>);
pub type FnAcquireProfilingLock = for<'a> unsafe extern "system" fn(
    vk::Device,
    *const vk::AcquireProfilingLockInfoKHR<'a>,
) -> vk::Result;
pub type FnReleaseProfilingLock = unsafe extern "system" fn(vk::Device);

pub struct OptionalCommands {
    pub bind_buffer_memory2: Option<vk::PFN_vkBindBufferMemory2>,
    pub bind_image_memory2: Option<vk::PFN_vkBindImageMemory2>,
    pub set_logic_op: Option<FnCmdSetLogicOp>,
    pub set_color_write_enable: Option<FnCmdSetColorWriteEnable>,
    pub bind_index_buffer2: Option<FnCmdBindIndexBuffer2>,
    pub set_depth_bias2: Option<FnCmdSetDepthBias2>,
    pub set_alpha_to_coverage_enable: Option<FnCmdSetBool>,
    pub set_alpha_to_one_enable: Option<FnCmdSetBool>,
    pub set_line_stipple_enable: Option<FnCmdSetBool>,
    pub set_color_blend_enable: Option<FnCmdSetColorBlendEnable>,
    pub set_color_blend_equation: Option<FnCmdSetColorBlendEquation>,
    pub set_logic_op_enable: Option<FnCmdSetBool>,
    pub set_rasterizer_discard_enable: Option<FnCmdSetBool>,
    pub set_primitive_restart_index: Option<FnCmdSetUint>,
    pub set_patch_control_points: Option<FnCmdSetUint>,
    pub set_tessellation_domain_origin: Option<FnCmdSetTessellationDomainOrigin>,
    pub set_depth_clip_enable: Option<FnCmdSetBool>,
    pub set_depth_clip_negative_one_to_one: Option<FnCmdSetBool>,
    pub set_line_stipple: Option<FnCmdSetLineStipple>,
    pub push_descriptor_set: Option<FnCmdPushDescriptorSet>,
    pub begin_query_indexed: Option<FnCmdBeginQueryIndexed>,
    pub end_query_indexed: Option<FnCmdEndQueryIndexed>,
    pub acquire_profiling_lock: Option<FnAcquireProfilingLock>,
    pub release_profiling_lock: Option<FnReleaseProfilingLock>,
    pub set_viewport_with_count: Option<FnCmdSetViewportWithCount>,
    pub set_scissor_with_count: Option<FnCmdSetScissorWithCount>,
    pub begin_conditional_rendering: Option<FnCmdBeginConditionalRendering>,
    pub end_conditional_rendering: Option<FnCmdEndConditionalRendering>,
    pub draw_multi: Option<FnCmdDrawMulti>,
    pub draw_multi_indexed: Option<FnCmdDrawMultiIndexed>,
    pub write_buffer_marker: Option<FnCmdWriteBufferMarker>,
    pub write_buffer_marker2: Option<FnCmdWriteBufferMarker2>,
    pub set_polygon_mode: Option<FnCmdSetPolygonMode>,
    pub set_rasterization_samples: Option<FnCmdSetRasterizationSamples>,
    pub set_sample_mask: Option<FnCmdSetSampleMask>,
    pub set_color_write_mask: Option<FnCmdSetColorWriteMask>,
    pub set_vertex_input: Option<FnCmdSetVertexInput>,
    pub set_provoking_vertex_mode: Option<FnCmdSetProvokingVertexMode>,
    pub set_line_rasterization_mode: Option<FnCmdSetLineRasterizationMode>,
    pub set_sample_locations: Option<FnCmdSetSampleLocations>,
    pub cmd_next_subpass2: Option<FnCmdNextSubpass2>,
    pub cmd_end_render_pass2: Option<FnCmdEndRenderPass2>,
    pub cmd_end_rendering2: Option<FnCmdEndRendering2>,
    pub set_rendering_attachment_locations: Option<FnCmdSetRenderingAttachmentLocations>,
    pub set_rendering_input_attachment_indices: Option<FnCmdSetRenderingInputAttachmentIndices>,
    pub set_depth_clamp_enable: Option<FnCmdSetBool>,
    pub set_rasterization_stream: Option<FnCmdSetUint>,
    pub set_conservative_rasterization_mode: Option<FnCmdSetConservativeRasterizationMode>,
    pub set_extra_primitive_overestimation_size: Option<FnCmdSetExtraPrimitiveOverestimationSize>,
    pub set_sample_locations_enable: Option<FnCmdSetBool>,
    pub set_color_blend_advanced: Option<FnCmdSetColorBlendAdvanced>,
    pub set_fragment_shading_rate: Option<FnCmdSetFragmentShadingRate>,
    pub set_discard_rectangle: Option<FnCmdSetRectRange>,
    pub set_discard_rectangle_enable: Option<FnCmdSetBool>,
    pub set_discard_rectangle_mode: Option<FnCmdSetDiscardRectangleMode>,
    pub set_exclusive_scissor: Option<FnCmdSetRectRange>,
    pub set_exclusive_scissor_enable: Option<FnCmdSetExclusiveScissorEnable>,
    pub set_viewport_w_scaling: Option<FnCmdSetViewportWScaling>,
    pub set_viewport_w_scaling_enable: Option<FnCmdSetBool>,
    pub set_coarse_sample_order: Option<FnCmdSetCoarseSampleOrder>,
    pub set_coverage_modulation_table: Option<FnCmdSetCoverageModulationTable>,
    pub set_coverage_modulation_mode: Option<FnCmdSetCoverageModulationMode>,
    pub set_coverage_modulation_table_enable: Option<FnCmdSetBool>,
    pub set_coverage_reduction_mode: Option<FnCmdSetCoverageReductionMode>,
    pub draw_mesh_tasks: Option<FnCmdDrawMeshTasks>,
    pub draw_mesh_tasks_indirect: Option<FnCmdDrawMeshTasksIndirect>,
    pub draw_mesh_tasks_indirect_count: Option<FnCmdDrawMeshTasksIndirectCount>,
    pub draw_mesh_tasks_nv: Option<FnCmdDrawMeshTasksNv>,
    pub create_shaders: Option<FnCreateShaders>,
    pub destroy_shader: Option<FnDestroyShader>,
    pub bind_shaders: Option<FnCmdBindShaders>,
    pub set_ray_tracing_pipeline_stack_size: Option<FnCmdSetRayTracingPipelineStackSize>,
    pub write_acceleration_structures_properties:
        Option<FnCmdWriteAccelerationStructuresProperties>,
    pub cmd_trace_rays_indirect2: Option<FnCmdTraceRaysIndirect2>,
    pub cmd_bind_transform_feedback_buffers: Option<FnCmdBindTransformFeedbackBuffers>,
    pub cmd_begin_transform_feedback: Option<FnCmdTransformFeedback>,
    pub cmd_end_transform_feedback: Option<FnCmdTransformFeedback>,
    pub cmd_draw_indirect_byte_count: Option<FnCmdDrawIndirectByteCount>,
    pub cmd_copy_memory: Option<crate::address::FnCmdCopyMemory>,
    pub cmd_copy_memory_to_image: Option<crate::address::FnCmdCopyMemoryToImage>,
    pub cmd_copy_image_to_memory: Option<crate::address::FnCmdCopyImageToMemory>,
    pub cmd_bind_index_buffer3: Option<crate::address::FnCmdBindIndexBuffer3>,
    pub cmd_bind_vertex_buffers3: Option<crate::address::FnCmdBindVertexBuffers3>,
    pub cmd_bind_transform_feedback_buffers2:
        Option<crate::address::FnCmdBindTransformFeedbackBuffers2>,
    pub cmd_begin_transform_feedback2: Option<crate::address::FnCmdTransformFeedback2>,
    pub cmd_end_transform_feedback2: Option<crate::address::FnCmdTransformFeedback2>,
    pub cmd_draw_indirect_byte_count2: Option<crate::address::FnCmdDrawIndirectByteCount2>,
    pub cmd_copy_query_pool_results_to_memory:
        Option<crate::address::FnCmdCopyQueryPoolResultsToMemory>,
    pub cmd_dispatch_indirect2: Option<crate::address::FnCmdDispatchIndirect2>,
    pub cmd_draw_indirect2: Option<crate::address::FnCmdDrawIndirect2>,
    pub cmd_draw_indexed_indirect2: Option<crate::address::FnCmdDrawIndirect2>,
    pub cmd_draw_indirect_count2: Option<crate::address::FnCmdDrawIndirectCount2>,
    pub cmd_draw_indexed_indirect_count2: Option<crate::address::FnCmdDrawIndirectCount2>,
    pub cmd_draw_mesh_tasks_indirect2: Option<crate::address::FnCmdDrawIndirect2>,
    pub cmd_draw_mesh_tasks_indirect_count2: Option<crate::address::FnCmdDrawIndirectCount2>,
    pub cmd_fill_memory: Option<crate::address::FnCmdFillMemory>,
    pub cmd_update_memory: Option<crate::address::FnCmdUpdateMemory>,
    pub cmd_begin_conditional_rendering2: Option<crate::address::FnCmdBeginConditionalRendering2>,
    pub cmd_convert_cooperative_vector_matrix:
        Option<crate::address::FnCmdConvertCooperativeVectorMatrix>,
    pub cmd_write_marker_to_memory: Option<crate::address::FnCmdWriteMarkerToMemoryAmd>,
    pub cmd_resolve_image2: Option<FnCmdResolveImage2>,
    pub cmd_bind_resource_heap: Option<FnCmdBindHeap>,
    pub cmd_bind_sampler_heap: Option<FnCmdBindHeap>,
    pub cmd_push_data: Option<FnCmdPushData>,
    pub cmd_begin_custom_resolve_ext: Option<crate::address::FnCmdBeginCustomResolve>,
    pub write_resource_descriptors: Option<FnWriteResourceDescriptors>,
    pub write_sampler_descriptors: Option<FnWriteSamplerDescriptors>,
    pub register_custom_border_color: Option<FnRegisterCustomBorderColor>,
    pub unregister_custom_border_color: Option<FnUnregisterCustomBorderColor>,
    pub bind_shading_rate_image: Option<FnCmdBindShadingRateImage>,
    pub set_viewport_shading_rate_palette: Option<FnCmdSetViewportShadingRatePalette>,
    pub set_shading_rate_image_enable: Option<FnCmdSetBool>,
    pub set_viewport_swizzle: Option<FnCmdSetViewportSwizzle>,
    pub set_coverage_to_color_enable: Option<FnCmdSetBool>,
    pub set_coverage_to_color_location: Option<FnCmdSetUint>,
    pub set_fragment_shading_rate_enum: Option<FnCmdSetFragmentShadingRateEnum>,
    pub set_representative_fragment_test_enable: Option<FnCmdSetBool>,
    pub set_attachment_feedback_loop_enable: Option<FnCmdSetUint>,
    pub set_compute_occupancy_priority: Option<FnCmdSetComputeOccupancyPriorityNv>,
    pub set_dispatch_parameters: Option<FnCmdSetDispatchParametersArm>,
    pub set_depth_clamp_range: Option<crate::address::FnCmdSetDepthClampRange>,
    pub create_micromap: Option<vk::PFN_vkCreateMicromapEXT>,
    pub destroy_micromap: Option<vk::PFN_vkDestroyMicromapEXT>,
    pub cmd_build_micromaps: Option<vk::PFN_vkCmdBuildMicromapsEXT>,
    pub cmd_copy_micromap: Option<vk::PFN_vkCmdCopyMicromapEXT>,
    pub cmd_copy_micromap_to_memory: Option<vk::PFN_vkCmdCopyMicromapToMemoryEXT>,
    pub cmd_copy_memory_to_micromap: Option<vk::PFN_vkCmdCopyMemoryToMicromapEXT>,
    pub cmd_write_micromaps_properties: Option<vk::PFN_vkCmdWriteMicromapsPropertiesEXT>,
    pub cmd_update_pipeline_indirect_buffer_nv: Option<vk::PFN_vkCmdUpdatePipelineIndirectBufferNV>,
    pub cmd_bind_pipeline_shader_group_nv: Option<vk::PFN_vkCmdBindPipelineShaderGroupNV>,
    pub build_micromaps: Option<vk::PFN_vkBuildMicromapsEXT>,
    pub get_micromap_build_sizes: Option<vk::PFN_vkGetMicromapBuildSizesEXT>,
    pub create_acceleration_structure2: Option<crate::address::FnCreateAccelerationStructure2>,
    pub create_optical_flow_session: Option<vk::PFN_vkCreateOpticalFlowSessionNV>,
    pub destroy_optical_flow_session: Option<vk::PFN_vkDestroyOpticalFlowSessionNV>,
    pub bind_optical_flow_session_image: Option<vk::PFN_vkBindOpticalFlowSessionImageNV>,
    pub cmd_optical_flow_execute: Option<vk::PFN_vkCmdOpticalFlowExecuteNV>,
    pub cmd_copy_memory_indirect_khr: Option<crate::address::FnCmdCopyMemoryIndirectKhr>,
    pub cmd_copy_memory_indirect_nv: Option<crate::address::FnCmdCopyMemoryIndirectNv>,
    pub cmd_copy_memory_to_image_indirect_khr:
        Option<crate::address::FnCmdCopyMemoryToImageIndirectKhr>,
    pub cmd_copy_memory_to_image_indirect_nv:
        Option<crate::address::FnCmdCopyMemoryToImageIndirectNv>,
    pub cmd_decompress_memory_ext: Option<crate::address::FnCmdDecompressMemoryExt>,
    pub cmd_decompress_memory_indirect_count_ext:
        Option<crate::address::FnCmdDecompressMemoryIndirectCountExt>,
    pub cmd_decompress_memory_nv: Option<crate::address::FnCmdDecompressMemoryNv>,
    pub cmd_decompress_memory_indirect_count_nv:
        Option<crate::address::FnCmdDecompressMemoryIndirectCountNv>,
    pub cmd_set_performance_marker_intel: Option<crate::address::FnCmdSetPerformanceMarkerIntel>,
    pub cmd_set_performance_override_intel:
        Option<crate::address::FnCmdSetPerformanceOverrideIntel>,
    pub cmd_set_performance_stream_marker_intel:
        Option<crate::address::FnCmdSetPerformanceStreamMarkerIntel>,
    pub cmd_set_checkpoint_nv: Option<crate::address::FnCmdSetCheckpointNv>,
    pub cmd_bind_invocation_mask_huawei: Option<crate::address::FnCmdBindInvocationMaskHuawei>,
    pub cmd_draw_cluster_huawei: Option<crate::address::FnCmdDrawClusterHuawei>,
    pub cmd_draw_cluster_indirect_huawei: Option<crate::address::FnCmdDrawClusterIndirectHuawei>,
    pub cmd_subpass_shading_huawei: Option<crate::address::FnCmdSimple>,
    pub cmd_begin_per_tile_execution_qcom: Option<crate::address::FnCmdPerTileBeginQcom>,
    pub cmd_end_per_tile_execution_qcom: Option<crate::address::FnCmdPerTileEndQcom>,
    pub cmd_dispatch_tile_qcom: Option<crate::address::FnCmdDispatchTileQcom>,
    pub cmd_bind_tile_memory_qcom: Option<crate::address::FnCmdBindTileMemoryQcom>,
    pub cmd_build_cluster_acceleration_structure_indirect_nv:
        Option<crate::address::FnCmdBuildClusterAccelerationStructureIndirectNv>,
    pub cmd_build_partitioned_acceleration_structures_nv:
        Option<crate::address::FnCmdBuildPartitionedAccelerationStructuresNv>,
    pub create_cuda_module: Option<vk::PFN_vkCreateCudaModuleNV>,
    pub destroy_cuda_module: Option<vk::PFN_vkDestroyCudaModuleNV>,
    pub create_cuda_function: Option<vk::PFN_vkCreateCudaFunctionNV>,
    pub destroy_cuda_function: Option<vk::PFN_vkDestroyCudaFunctionNV>,
    pub cmd_cuda_launch_kernel_nv: Option<vk::PFN_vkCmdCudaLaunchKernelNV>,
    pub create_cu_module_nvx: Option<vk::PFN_vkCreateCuModuleNVX>,
    pub destroy_cu_module_nvx: Option<vk::PFN_vkDestroyCuModuleNVX>,
    pub create_cu_function_nvx: Option<vk::PFN_vkCreateCuFunctionNVX>,
    pub destroy_cu_function_nvx: Option<vk::PFN_vkDestroyCuFunctionNVX>,
    pub cmd_cu_launch_kernel_nvx: Option<vk::PFN_vkCmdCuLaunchKernelNVX>,
    pub create_tensor_arm: Option<FnCreateTensorArm>,
    pub destroy_tensor_arm: Option<FnDestroyTensorArm>,
    pub create_tensor_view_arm: Option<FnCreateTensorViewArm>,
    pub destroy_tensor_view_arm: Option<FnDestroyTensorViewArm>,
    pub get_tensor_memory_requirements_arm: Option<FnGetTensorMemoryRequirementsArm>,
    pub bind_tensor_memory_arm: Option<FnBindTensorMemoryArm>,
    pub cmd_copy_tensor_arm: Option<FnCmdCopyTensorArm>,
    pub create_data_graph_pipelines_arm: Option<FnCreateDataGraphPipelinesArm>,
    pub create_data_graph_pipeline_session_arm: Option<FnCreateDataGraphPipelineSessionArm>,
    pub destroy_data_graph_pipeline_session_arm: Option<FnDestroyDataGraphPipelineSessionArm>,
    pub get_data_graph_pipeline_session_memory_requirements_arm:
        Option<FnGetDataGraphPipelineSessionMemoryRequirementsArm>,
    pub bind_data_graph_pipeline_session_memory_arm:
        Option<FnBindDataGraphPipelineSessionMemoryArm>,
    pub cmd_dispatch_data_graph_arm: Option<FnCmdDispatchDataGraphArm>,
    pub create_execution_graph_pipelines_amdx: Option<FnCreateExecutionGraphPipelinesAmdx>,
    pub get_execution_graph_pipeline_node_index_amdx:
        Option<FnGetExecutionGraphPipelineNodeIndexAmdx>,
    pub cmd_initialize_graph_scratch_memory_amdx: Option<FnCmdInitializeGraphScratchMemoryAmdx>,
    pub cmd_dispatch_graph_amdx: Option<FnCmdDispatchGraphAmdx>,
    pub cmd_dispatch_graph_indirect_amdx: Option<FnCmdDispatchGraphIndirectAmdx>,
    pub cmd_dispatch_graph_indirect_count_amdx: Option<FnCmdDispatchGraphIndirectCountAmdx>,
    pub get_image_view_handle_nvx: Option<FnGetImageViewHandleNvx>,
    pub get_image_view_handle64_nvx: Option<FnGetImageViewHandle64Nvx>,
    pub get_image_view_address_nvx: Option<FnGetImageViewAddressNvx>,
    pub get_device_combined_image_sampler_index_nvx:
        Option<FnGetDeviceCombinedImageSamplerIndexNvx>,
    pub create_video_session_khr: Option<FnVideoCreateSession>,
    pub destroy_video_session_khr: Option<FnVideoDestroySession>,
    pub get_video_session_memory_requirements_khr: Option<FnVideoGetSessionMemoryRequirements>,
    pub bind_video_session_memory_khr: Option<FnVideoBindSessionMemory>,
    pub create_video_session_parameters_khr: Option<FnVideoCreateSessionParameters>,
    pub update_video_session_parameters_khr: Option<FnVideoUpdateSessionParameters>,
    pub destroy_video_session_parameters_khr: Option<FnVideoDestroySessionParameters>,
    pub cmd_begin_video_coding_khr: Option<FnVideoCmdBeginCoding>,
    pub cmd_control_video_coding_khr: Option<FnVideoCmdControlCoding>,
    pub cmd_decode_video_khr: Option<FnVideoCmdDecode>,
    pub cmd_encode_video_khr: Option<FnVideoCmdEncode>,
    pub cmd_end_video_coding_khr: Option<FnVideoCmdEndCoding>,
    pub create_gpa_session_amd: Option<FnCreateGpaSessionAmd>,
    pub destroy_gpa_session_amd: Option<FnDestroyGpaSessionAmd>,
    pub set_gpa_device_clock_mode_amd: Option<FnSetGpaDeviceClockModeAmd>,
    pub get_gpa_device_clock_info_amd: Option<FnGetGpaDeviceClockInfoAmd>,
    pub cmd_begin_gpa_session_amd: Option<FnCmdBeginGpaSessionAmd>,
    pub cmd_end_gpa_session_amd: Option<FnCmdEndGpaSessionAmd>,
    pub cmd_begin_gpa_sample_amd: Option<FnCmdBeginGpaSampleAmd>,
    pub cmd_end_gpa_sample_amd: Option<FnCmdEndGpaSampleAmd>,
    pub get_gpa_session_status_amd: Option<FnGetGpaSessionStatusAmd>,
    pub get_gpa_session_results_amd: Option<FnGetGpaSessionResultsAmd>,
    pub reset_gpa_session_amd: Option<FnResetGpaSessionAmd>,
    pub cmd_copy_gpa_session_results_amd: Option<FnCmdCopyGpaSessionResultsAmd>,
    pub cmd_push_constants2: Option<FnCmdPushConstants2>,
    pub create_pipeline_binaries_khr: Option<FnCreatePipelineBinariesKhr>,
    pub destroy_pipeline_binary_khr: Option<FnDestroyPipelineBinaryKhr>,
    pub create_shader_instrumentation_arm: Option<FnCreateShaderInstrumentationArm>,
    pub destroy_shader_instrumentation_arm: Option<FnDestroyShaderInstrumentationArm>,
    pub cmd_begin_shader_instrumentation_arm: Option<FnCmdBeginShaderInstrumentationArm>,
    pub cmd_end_shader_instrumentation_arm: Option<FnCmdEndShaderInstrumentationArm>,
    pub create_external_compute_queue_nv: Option<FnCreateExternalComputeQueueNv>,
    pub destroy_external_compute_queue_nv: Option<FnDestroyExternalComputeQueueNv>,
    pub get_external_compute_queue_data_nv: Option<FnGetExternalComputeQueueDataNv>,
    pub create_deferred_operation_khr: Option<vk::PFN_vkCreateDeferredOperationKHR>,
    pub destroy_deferred_operation_khr: Option<vk::PFN_vkDestroyDeferredOperationKHR>,
    pub get_deferred_operation_max_concurrency_khr:
        Option<vk::PFN_vkGetDeferredOperationMaxConcurrencyKHR>,
    pub get_deferred_operation_result_khr: Option<vk::PFN_vkGetDeferredOperationResultKHR>,
    pub deferred_operation_join_khr: Option<vk::PFN_vkDeferredOperationJoinKHR>,
}

#[repr(C)]
pub struct PerformanceMarkerInfoIntel {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub marker: u64,
}

#[repr(C)]
pub struct PerformanceOverrideInfoIntel {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub ty: i32,
    pub enable: vk::Bool32,
    pub parameter: u64,
}

#[repr(C)]
pub struct PerformanceStreamMarkerInfoIntel {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub marker: u32,
}

pub const STRUCTURE_TYPE_PERFORMANCE_MARKER_INFO_INTEL: i32 = 1_000_210_002;
pub const STRUCTURE_TYPE_PERFORMANCE_OVERRIDE_INFO_INTEL: i32 = 1_000_210_004;
pub const STRUCTURE_TYPE_PERFORMANCE_STREAM_MARKER_INFO_INTEL: i32 = 1_000_210_003;

#[repr(C)]
pub struct ResourceDescriptorInfo {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub descriptor_type: i32,
    pub data: *const DeviceAddressRange,
}

#[repr(C)]
pub struct TexelBufferDescriptorInfo {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub format: i32,
    pub address_range: DeviceAddressRange,
}

#[repr(C)]
pub struct ImageDescriptorInfo {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub view: *const std::ffi::c_void,
    pub layout: i32,
}

#[repr(C)]
pub struct ImageViewMinLodCreateInfo {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub min_lod: f32,
}

#[repr(C)]
pub struct ImageViewSlicedCreateInfo {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub slice_offset: u32,
    pub slice_count: u32,
}

#[repr(C)]
pub struct ImageViewAstcDecodeMode {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub decode_mode: i32,
}

#[repr(C)]
pub struct Offset2D {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
pub struct Extent2D {
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
pub struct ImageViewSampleWeightCreateInfo {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub filter_center: Offset2D,
    pub filter_size: Extent2D,
    pub num_phases: u32,
}

#[repr(C)]
pub struct HostAddressRangeMut {
    pub address: *mut std::ffi::c_void,
    pub size: usize,
}

pub type FnWriteResourceDescriptors = unsafe extern "system" fn(
    vk::Device,
    u32,
    *const ResourceDescriptorInfo,
    *const HostAddressRangeMut,
) -> vk::Result;

pub type FnWriteSamplerDescriptors = unsafe extern "system" fn(
    vk::Device,
    u32,
    *const vk::SamplerCreateInfo<'static>,
    *const HostAddressRangeMut,
) -> vk::Result;

pub type FnRegisterCustomBorderColor = unsafe extern "system" fn(
    vk::Device,
    *const vk::SamplerCustomBorderColorCreateInfoEXT<'static>,
    vk::Bool32,
    *mut u32,
) -> vk::Result;

pub type FnUnregisterCustomBorderColor = unsafe extern "system" fn(vk::Device, u32);
pub type FnCreateExternalComputeQueueNv = unsafe extern "system" fn(
    vk::Device,
    *const lampas_model::vulkan::external_compute::ExternalComputeQueueCreateInfoNv,
    *const std::ffi::c_void,
    *mut lampas_model::vulkan::external_compute::ExternalComputeQueueNv,
) -> vk::Result;
pub type FnDestroyExternalComputeQueueNv = unsafe extern "system" fn(
    vk::Device,
    lampas_model::vulkan::external_compute::ExternalComputeQueueNv,
    *const std::ffi::c_void,
);
pub type FnGetExternalComputeQueueDataNv = unsafe extern "system" fn(
    lampas_model::vulkan::external_compute::ExternalComputeQueueNv,
    *mut lampas_model::vulkan::external_compute::ExternalComputeQueueDataParamsNv,
    *mut std::ffi::c_void,
);

pub type FnCmdBindShadingRateImage =
    unsafe extern "system" fn(vk::CommandBuffer, vk::ImageView, vk::ImageLayout);
pub type FnCmdSetViewportShadingRatePalette = unsafe extern "system" fn(
    vk::CommandBuffer,
    u32,
    u32,
    *const vk::ShadingRatePaletteNV<'static>,
);
pub type FnCmdSetViewportSwizzle =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const vk::ViewportSwizzleNV);
pub type FnCmdSetFragmentShadingRateEnum = unsafe extern "system" fn(
    vk::CommandBuffer,
    vk::FragmentShadingRateNV,
    *const [vk::FragmentShadingRateCombinerOpKHR; 2],
);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DeviceAddressRange {
    pub address: u64,
    pub size: u64,
}

#[repr(C)]
pub struct BindHeapInfo {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub heap_range: DeviceAddressRange,
    pub reserved_range_offset: u64,
    pub reserved_range_size: u64,
}

#[repr(C)]
pub struct HostAddressRangeConst {
    pub address: *const std::ffi::c_void,
    pub size: usize,
}

#[repr(C)]
pub struct PushDataInfo {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub offset: u32,
    pub data: HostAddressRangeConst,
}

pub type FnCmdBindHeap = unsafe extern "system" fn(vk::CommandBuffer, *const BindHeapInfo);
pub type FnCmdResolveImage2 =
    unsafe extern "system" fn(vk::CommandBuffer, *const vk::ResolveImageInfo2<'_>);
pub type FnCmdPushData = unsafe extern "system" fn(vk::CommandBuffer, *const PushDataInfo);
pub type FnCmdPushConstants2 =
    unsafe extern "system" fn(vk::CommandBuffer, *const vk::PushConstantsInfoKHR<'_>);
pub type FnCreatePipelineBinariesKhr = unsafe extern "system" fn(
    vk::Device,
    *const lampas_model::vulkan::binary::PipelineBinaryCreateInfoKhr,
    *const std::ffi::c_void,
    *mut lampas_model::vulkan::binary::PipelineBinaryHandlesInfoKhr,
) -> vk::Result;
pub type FnDestroyPipelineBinaryKhr =
    unsafe extern "system" fn(vk::Device, u64, *const std::ffi::c_void);
pub type FnCreateShaderInstrumentationArm = unsafe extern "system" fn(
    vk::Device,
    *const lampas_model::vulkan::instrumentation::ShaderInstrumentationCreateInfoArm,
    *const std::ffi::c_void,
    *mut u64,
) -> vk::Result;
pub type FnDestroyShaderInstrumentationArm =
    unsafe extern "system" fn(vk::Device, u64, *const std::ffi::c_void);
pub type FnCmdBeginShaderInstrumentationArm = unsafe extern "system" fn(vk::CommandBuffer, u64);
pub type FnCmdEndShaderInstrumentationArm = unsafe extern "system" fn(vk::CommandBuffer);

pub type FnCmdBindTransformFeedbackBuffers = unsafe extern "system" fn(
    vk::CommandBuffer,
    u32,
    u32,
    *const vk::Buffer,
    *const vk::DeviceSize,
    *const vk::DeviceSize,
);
pub type FnCmdTransformFeedback = unsafe extern "system" fn(
    vk::CommandBuffer,
    u32,
    u32,
    *const vk::Buffer,
    *const vk::DeviceSize,
);
pub type FnCmdDrawIndirectByteCount =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, vk::Buffer, vk::DeviceSize, u32, u32);

pub type FnCmdTraceRaysIndirect2 = unsafe extern "system" fn(vk::CommandBuffer, vk::DeviceAddress);

pub type FnCmdDrawMeshTasks = unsafe extern "system" fn(vk::CommandBuffer, u32, u32, u32);
pub type FnCmdBeginQueryIndexed =
    unsafe extern "system" fn(vk::CommandBuffer, vk::QueryPool, u32, vk::QueryControlFlags, u32);
pub type FnCmdEndQueryIndexed =
    unsafe extern "system" fn(vk::CommandBuffer, vk::QueryPool, u32, u32);
pub type FnCmdDrawMeshTasksIndirect =
    unsafe extern "system" fn(vk::CommandBuffer, vk::Buffer, vk::DeviceSize, u32, u32);
pub type FnCmdDrawMeshTasksIndirectCount = unsafe extern "system" fn(
    vk::CommandBuffer,
    vk::Buffer,
    vk::DeviceSize,
    vk::Buffer,
    vk::DeviceSize,
    u32,
    u32,
);
pub type FnCmdDrawMeshTasksNv = unsafe extern "system" fn(vk::CommandBuffer, u32, u32);
pub type FnCreateShaders = unsafe extern "system" fn(
    vk::Device,
    u32,
    *const ash::vk::ShaderCreateInfoEXT<'_>,
    *const vk::AllocationCallbacks<'_>,
    *mut ash::vk::ShaderEXT,
) -> vk::Result;
pub type FnDestroyShader =
    unsafe extern "system" fn(vk::Device, ash::vk::ShaderEXT, *const vk::AllocationCallbacks<'_>);
pub type FnCmdBindShaders = unsafe extern "system" fn(
    vk::CommandBuffer,
    u32,
    *const vk::ShaderStageFlags,
    *const ash::vk::ShaderEXT,
);

pub type FnCmdDrawMulti =
    unsafe extern "system" fn(vk::CommandBuffer, u32, *const vk::MultiDrawInfoEXT, u32, u32, u32);
pub type FnCmdDrawMultiIndexed = unsafe extern "system" fn(
    vk::CommandBuffer,
    u32,
    *const vk::MultiDrawIndexedInfoEXT,
    u32,
    u32,
    u32,
    *const i32,
);
pub type FnCmdWriteBufferMarker =
    unsafe extern "system" fn(vk::CommandBuffer, vk::PipelineStageFlags, vk::Buffer, u64, u32);
pub type FnCmdWriteBufferMarker2 =
    unsafe extern "system" fn(vk::CommandBuffer, vk::PipelineStageFlags2, vk::Buffer, u64, u32);
pub type FnCmdSetPolygonMode = unsafe extern "system" fn(vk::CommandBuffer, vk::PolygonMode);
pub type FnCmdSetRasterizationSamples =
    unsafe extern "system" fn(vk::CommandBuffer, vk::SampleCountFlags);
pub type FnCmdSetSampleMask =
    unsafe extern "system" fn(vk::CommandBuffer, vk::SampleCountFlags, *const vk::SampleMask);
pub type FnCmdSetColorWriteMask =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const vk::ColorComponentFlags);
pub type FnCmdSetVertexInput = unsafe extern "system" fn(
    vk::CommandBuffer,
    u32,
    *const vk::VertexInputBindingDescription2EXT<'_>,
    u32,
    *const vk::VertexInputAttributeDescription2EXT<'_>,
);
pub type FnCmdSetProvokingVertexMode =
    unsafe extern "system" fn(vk::CommandBuffer, vk::ProvokingVertexModeEXT);
pub type FnCmdSetLineRasterizationMode =
    unsafe extern "system" fn(vk::CommandBuffer, vk::LineRasterizationModeKHR);
pub type FnCmdSetSampleLocations =
    for<'a> unsafe extern "system" fn(vk::CommandBuffer, *const vk::SampleLocationsInfoEXT<'a>);
pub type FnCmdSetRenderingAttachmentLocations = for<'a> unsafe extern "system" fn(
    vk::CommandBuffer,
    *const vk::RenderingAttachmentLocationInfoKHR<'a>,
);
pub type FnCmdSetRenderingInputAttachmentIndices = for<'a> unsafe extern "system" fn(
    vk::CommandBuffer,
    *const vk::RenderingInputAttachmentIndexInfoKHR<'a>,
);

pub type FnCmdBeginConditionalRendering = for<'a> unsafe extern "system" fn(
    vk::CommandBuffer,
    *const vk::ConditionalRenderingBeginInfoEXT<'a>,
);
pub type FnCmdEndConditionalRendering = unsafe extern "system" fn(vk::CommandBuffer);

pub type FnCmdSetViewportWithCount =
    unsafe extern "system" fn(vk::CommandBuffer, u32, *const vk::Viewport);
pub type FnCmdSetScissorWithCount =
    unsafe extern "system" fn(vk::CommandBuffer, u32, *const vk::Rect2D);

pub type FnCmdPushDescriptorSet = for<'a> unsafe extern "system" fn(
    vk::CommandBuffer,
    vk::PipelineBindPoint,
    vk::PipelineLayout,
    u32,
    u32,
    *const vk::WriteDescriptorSet<'a>,
);

pub type FnCmdSetLogicOp = unsafe extern "system" fn(vk::CommandBuffer, vk::LogicOp);
pub type FnCmdSetColorWriteEnable =
    unsafe extern "system" fn(vk::CommandBuffer, u32, *const vk::Bool32);
pub type FnCmdBindIndexBuffer2 = unsafe extern "system" fn(
    vk::CommandBuffer,
    vk::Buffer,
    vk::DeviceSize,
    vk::DeviceSize,
    vk::IndexType,
);
pub type FnCmdSetDepthBias2 =
    for<'a> unsafe extern "system" fn(vk::CommandBuffer, *const vk::DepthBiasInfoEXT<'a>);
pub type FnCmdSetBool = unsafe extern "system" fn(vk::CommandBuffer, vk::Bool32);
pub type FnCmdSetUint = unsafe extern "system" fn(vk::CommandBuffer, u32);
pub type FnCmdSetColorBlendEnable =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const vk::Bool32);
pub type FnCmdSetColorBlendEquation =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const vk::ColorBlendEquationEXT);
pub type FnCmdSetTessellationDomainOrigin =
    unsafe extern "system" fn(vk::CommandBuffer, vk::TessellationDomainOrigin);
pub type FnCmdSetLineStipple = unsafe extern "system" fn(vk::CommandBuffer, u32, u16);
pub type FnCmdSetConservativeRasterizationMode =
    unsafe extern "system" fn(vk::CommandBuffer, vk::ConservativeRasterizationModeEXT);
pub type FnCmdSetExtraPrimitiveOverestimationSize =
    unsafe extern "system" fn(vk::CommandBuffer, f32);
pub type FnCmdSetColorBlendAdvanced =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const vk::ColorBlendAdvancedEXT);
pub type FnCmdSetFragmentShadingRate = unsafe extern "system" fn(
    vk::CommandBuffer,
    *const vk::Extent2D,
    *const [vk::FragmentShadingRateCombinerOpKHR; 2],
);
pub type FnCmdSetRectRange =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const vk::Rect2D);
pub type FnCmdSetViewportWScaling =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const vk::ViewportWScalingNV);
pub type FnCmdSetExclusiveScissorEnable =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const vk::Bool32);
pub type FnCmdSetCoarseSampleOrder = unsafe extern "system" fn(
    vk::CommandBuffer,
    vk::CoarseSampleOrderTypeNV,
    u32,
    *const vk::CoarseSampleOrderCustomNV<'_>,
);
pub type FnCmdSetCoverageModulationTable =
    unsafe extern "system" fn(vk::CommandBuffer, u32, *const f32);
pub type FnCmdSetDiscardRectangleMode =
    unsafe extern "system" fn(vk::CommandBuffer, vk::DiscardRectangleModeEXT);
pub type FnCmdSetCoverageModulationMode =
    unsafe extern "system" fn(vk::CommandBuffer, vk::CoverageModulationModeNV);
pub type FnCmdSetCoverageReductionMode =
    unsafe extern "system" fn(vk::CommandBuffer, vk::CoverageReductionModeNV);
pub type FnCmdSetRayTracingPipelineStackSize = unsafe extern "system" fn(vk::CommandBuffer, u32);
pub type FnCmdWriteAccelerationStructuresProperties = unsafe extern "system" fn(
    vk::CommandBuffer,
    u32,
    *const vk::AccelerationStructureKHR,
    vk::QueryType,
    vk::QueryPool,
    u32,
);

pub fn c_string(value: &str) -> Result<std::ffi::CString, crate::error::Error> {
    std::ffi::CString::new(value).map_err(|_| crate::error::Error::InvalidName(value.to_owned()))
}

pub fn raw_clear(value: lampas_image::ClearValue) -> vk::ClearValue {
    let mut clear = vk::ClearValue::default();
    match value {
        lampas_image::ClearValue::Float(components) => {
            clear.color = vk::ClearColorValue {
                float32: components,
            };
        }
        lampas_image::ClearValue::Uint(components) => {
            clear.color = vk::ClearColorValue { uint32: components };
        }
        lampas_image::ClearValue::Sint(components) => {
            clear.color = vk::ClearColorValue { int32: components };
        }
        lampas_image::ClearValue::DepthStencil { depth, stencil } => {
            clear.depth_stencil = vk::ClearDepthStencilValue { depth, stencil };
        }
    }
    clear
}

pub fn raw_stage_flags(bits: u32) -> vk::ShaderStageFlags {
    vk::ShaderStageFlags::from_raw(bits)
}

pub fn trace(message: &str) {
    if std::env::var_os("LAMPAS_REPLAY_TRACE").is_some() {
        eprintln!("w replay {message}");
    }
}

#[repr(C)]
pub(crate) struct BarrierAccessFlags3 {
    pub s_type: i32,
    pub p_next: *const std::ffi::c_void,
    pub source_access_3: u64,
    pub destination_access_3: u64,
}

pub(crate) const STRUCTURE_TYPE_MEMORY_BARRIER_ACCESS_FLAGS_3: i32 = 1_000_574_002;
