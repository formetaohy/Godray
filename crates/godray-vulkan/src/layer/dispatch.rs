use std::ffi::{CStr, c_char};

use ash::vk;

pub fn device_entry(name: *const c_char) -> vk::PFN_vkVoidFunction {
    let name = unsafe { CStr::from_ptr(name) };
    match name.to_bytes() {
        b"vkDestroyDevice" => entry(crate::layer::entry::destroy_device as *const ()),
        b"vkGetDeviceProcAddr" => entry(crate::layer::entry::get_device_proc_addr as *const ()),
        b"vkCreateBuffer" => entry(crate::layer::object::create_buffer as *const ()),
        b"vkDestroyBuffer" => entry(crate::layer::object::destroy_buffer as *const ()),
        b"vkCreateImage" => entry(crate::layer::object::create_image as *const ()),
        b"vkDestroyImage" => entry(crate::layer::object::destroy_image as *const ()),
        b"vkCreateImageView" => entry(crate::layer::object::create_image_view as *const ()),
        b"vkDestroyImageView" => entry(crate::layer::object::destroy_image_view as *const ()),
        b"vkCreateBufferView" => entry(crate::layer::object::create_buffer_view as *const ()),
        b"vkDestroyBufferView" => entry(crate::layer::object::destroy_buffer_view as *const ()),
        b"vkCreateSampler" => entry(crate::layer::object::create_sampler as *const ()),
        b"vkDestroySampler" => entry(crate::layer::object::destroy_sampler as *const ()),
        b"vkCreateShadersEXT" => entry(crate::layer::object::create_shaders as *const ()),
        b"vkDestroyShaderEXT" => entry(crate::layer::object::destroy_shader as *const ()),
        b"vkCreatePipelineBinariesKHR" => {
            entry(crate::layer::binary::create_pipeline_binaries_khr as *const ())
        }
        b"vkDestroyPipelineBinaryKHR" => {
            entry(crate::layer::binary::destroy_pipeline_binary_khr as *const ())
        }
        b"vkGetPipelineKeyKHR" => entry(crate::layer::binary::get_pipeline_key_khr as *const ()),
        b"vkGetPipelineBinaryDataKHR" => {
            entry(crate::layer::binary::get_pipeline_binary_data_khr as *const ())
        }
        b"vkReleaseCapturedPipelineDataKHR" => {
            entry(crate::layer::binary::release_captured_pipeline_data_khr as *const ())
        }
        b"vkCreateShaderInstrumentationARM" => {
            entry(crate::layer::instrumentation::create_shader_instrumentation_arm as *const ())
        }
        b"vkDestroyShaderInstrumentationARM" => {
            entry(crate::layer::instrumentation::destroy_shader_instrumentation_arm as *const ())
        }
        b"vkCmdBeginShaderInstrumentationARM" => {
            entry(crate::layer::instrumentation::cmd_begin_shader_instrumentation_arm as *const ())
        }
        b"vkCmdEndShaderInstrumentationARM" => {
            entry(crate::layer::instrumentation::cmd_end_shader_instrumentation_arm as *const ())
        }
        b"vkGetShaderInstrumentationValuesARM" => {
            entry(crate::layer::instrumentation::get_shader_instrumentation_values_arm as *const ())
        }
        b"vkClearShaderInstrumentationMetricsARM" => entry(
            crate::layer::instrumentation::clear_shader_instrumentation_metrics_arm as *const (),
        ),
        b"vkCmdBindShadersEXT" => entry(crate::layer::command::bind_shaders as *const ()),
        b"vkCreateSamplerYcbcrConversion" | b"vkCreateSamplerYcbcrConversionKHR" => {
            entry(crate::layer::object::create_sampler_ycbcr_conversion as *const ())
        }
        b"vkGetAndroidHardwareBufferPropertiesANDROID" => {
            entry(crate::layer::android::get_android_hardware_buffer_properties as *const ())
        }
        b"vkDestroySamplerYcbcrConversion" | b"vkDestroySamplerYcbcrConversionKHR" => {
            entry(crate::layer::object::destroy_sampler_ycbcr_conversion as *const ())
        }
        b"vkCreateShaderModule" => entry(crate::layer::object::create_shader_module as *const ()),
        b"vkDestroyShaderModule" => entry(crate::layer::object::destroy_shader_module as *const ()),
        b"vkCreateIndirectCommandsLayoutEXT" => {
            entry(crate::layer::object::create_indirect_commands_layout_ext as *const ())
        }
        b"vkDestroyIndirectCommandsLayoutEXT" => {
            entry(crate::layer::object::destroy_indirect_commands_layout_ext as *const ())
        }
        b"vkCreateIndirectCommandsLayoutNV" => {
            entry(crate::layer::object::create_indirect_commands_layout_nv as *const ())
        }
        b"vkDestroyIndirectCommandsLayoutNV" => {
            entry(crate::layer::object::destroy_indirect_commands_layout_nv as *const ())
        }
        b"vkCreateIndirectExecutionSetEXT" => {
            entry(crate::layer::object::create_indirect_execution_set_ext as *const ())
        }
        b"vkDestroyIndirectExecutionSetEXT" => {
            entry(crate::layer::object::destroy_indirect_execution_set_ext as *const ())
        }
        b"vkUpdateIndirectExecutionSetPipelineEXT" => {
            entry(crate::layer::object::update_indirect_execution_set_pipeline_ext as *const ())
        }
        b"vkUpdateIndirectExecutionSetShaderEXT" => {
            entry(crate::layer::object::update_indirect_execution_set_shader_ext as *const ())
        }
        b"vkCreateRenderPass" => entry(crate::layer::object::create_render_pass as *const ()),
        b"vkCreateRenderPass2" | b"vkCreateRenderPass2KHR" => {
            entry(crate::layer::object::create_render_pass2 as *const ())
        }
        b"vkDestroyRenderPass" => entry(crate::layer::object::destroy_render_pass as *const ()),
        b"vkCreateFramebuffer" => entry(crate::layer::object::create_framebuffer as *const ()),
        b"vkDestroyFramebuffer" => entry(crate::layer::object::destroy_framebuffer as *const ()),
        b"vkCreateDescriptorSetLayout" => {
            entry(crate::layer::object::create_descriptor_set_layout as *const ())
        }
        b"vkDestroyDescriptorSetLayout" => {
            entry(crate::layer::object::destroy_descriptor_set_layout as *const ())
        }
        b"vkCreatePipelineLayout" => {
            entry(crate::layer::object::create_pipeline_layout as *const ())
        }
        b"vkDestroyPipelineLayout" => {
            entry(crate::layer::object::destroy_pipeline_layout as *const ())
        }
        b"vkCreateGraphicsPipelines" => {
            entry(crate::layer::object::create_graphics_pipelines as *const ())
        }
        b"vkCreateComputePipelines" => {
            entry(crate::layer::object::create_compute_pipelines as *const ())
        }
        b"vkCreateExecutionGraphPipelinesAMDX" => {
            entry(crate::layer::object::create_execution_graph_pipelines as *const ())
        }
        b"vkGetExecutionGraphPipelineNodeIndexAMDX" => {
            entry(crate::layer::object::get_execution_graph_pipeline_node_index as *const ())
        }
        b"vkCmdInitializeGraphScratchMemoryAMDX" => {
            entry(crate::layer::command::initialize_graph_scratch_memory as *const ())
        }
        b"vkCmdDispatchGraphAMDX" => entry(crate::layer::command::dispatch_graph_amdx as *const ()),
        b"vkCmdDispatchGraphIndirectAMDX" => {
            entry(crate::layer::command::dispatch_graph_indirect_amdx as *const ())
        }
        b"vkCmdDispatchGraphIndirectCountAMDX" => {
            entry(crate::layer::command::dispatch_graph_indirect_count_amdx as *const ())
        }
        b"vkDestroyPipeline" => entry(crate::layer::object::destroy_pipeline as *const ()),
        b"vkAllocateDescriptorSets" => {
            entry(crate::layer::object::allocate_descriptor_sets as *const ())
        }
        b"vkFreeDescriptorSets" => entry(crate::layer::object::free_descriptor_sets as *const ()),
        b"vkResetDescriptorPool" => entry(crate::layer::object::reset_descriptor_pool as *const ()),
        b"vkDestroyDescriptorPool" => {
            entry(crate::layer::object::destroy_descriptor_pool as *const ())
        }
        b"vkCreateDescriptorUpdateTemplate" | b"vkCreateDescriptorUpdateTemplateKHR" => {
            entry(crate::layer::object::create_descriptor_update_template as *const ())
        }
        b"vkDestroyDescriptorUpdateTemplate" | b"vkDestroyDescriptorUpdateTemplateKHR" => {
            entry(crate::layer::object::destroy_descriptor_update_template as *const ())
        }
        b"vkUpdateDescriptorSetWithTemplate" | b"vkUpdateDescriptorSetWithTemplateKHR" => {
            entry(crate::layer::object::update_descriptor_set_with_template as *const ())
        }
        b"vkCmdPushDescriptorSetWithTemplateKHR" | b"vkCmdPushDescriptorSetWithTemplate" => {
            entry(crate::layer::command::push_descriptor_set_with_template as *const ())
        }
        b"vkUpdateDescriptorSets" => {
            entry(crate::layer::object::update_descriptor_sets as *const ())
        }
        b"vkCreateSwapchainKHR" => entry(crate::layer::object::create_swapchain as *const ()),
        b"vkDestroySwapchainKHR" => entry(crate::layer::object::destroy_swapchain as *const ()),
        b"vkGetSwapchainImagesKHR" => {
            entry(crate::layer::object::get_swapchain_images as *const ())
        }
        b"vkAcquireNextImageKHR" => entry(crate::layer::object::acquire_next_image as *const ()),
        b"vkAcquireNextImage2KHR" => entry(crate::layer::object::acquire_next_image2 as *const ()),
        b"vkGetDeviceQueue" => entry(crate::layer::object::get_device_queue as *const ()),
        b"vkGetDeviceQueue2" => entry(crate::layer::object::get_device_queue2 as *const ()),
        b"vkAllocateMemory" => entry(crate::layer::object::allocate_memory as *const ()),
        b"vkGetMemoryWin32HandleKHR" => {
            entry(crate::layer::object::get_memory_win32_handle as *const ())
        }
        b"vkGetMemoryFdKHR" => entry(crate::layer::object::get_memory_fd as *const ()),
        b"vkGetMemoryRemoteAddressNV" => {
            entry(crate::layer::object::get_memory_remote_address as *const ())
        }
        b"vkFreeMemory" => entry(crate::layer::object::free_memory as *const ()),
        b"vkBindBufferMemory" => entry(crate::layer::object::bind_buffer_memory as *const ()),
        b"vkBindImageMemory" => entry(crate::layer::object::bind_image_memory as *const ()),
        b"vkBindBufferMemory2" | b"vkBindBufferMemory2KHR" => {
            entry(crate::layer::object::bind_buffer_memory2 as *const ())
        }
        b"vkBindImageMemory2" | b"vkBindImageMemory2KHR" => {
            entry(crate::layer::object::bind_image_memory2 as *const ())
        }
        b"vkMapMemory" => entry(crate::layer::object::map_memory as *const ()),
        b"vkMapMemory2" | b"vkMapMemory2KHR" => {
            entry(crate::layer::object::map_memory2 as *const ())
        }
        b"vkUnmapMemory" => entry(crate::layer::object::unmap_memory as *const ()),
        b"vkUnmapMemory2" | b"vkUnmapMemory2KHR" => {
            entry(crate::layer::object::unmap_memory2 as *const ())
        }
        b"vkFlushMappedMemoryRanges" => {
            entry(crate::layer::object::flush_mapped_memory_ranges as *const ())
        }
        b"vkInvalidateMappedMemoryRanges" => {
            entry(crate::layer::object::invalidate_mapped_memory_ranges as *const ())
        }
        b"vkSetEvent" => entry(crate::layer::event::set_event as *const ()),
        b"vkResetEvent" => entry(crate::layer::event::reset_event as *const ()),
        b"vkCreateSemaphore" => entry(crate::layer::object::create_semaphore as *const ()),
        b"vkDestroySemaphore" => entry(crate::layer::object::destroy_semaphore as *const ()),
        b"vkAllocateCommandBuffers" => {
            entry(crate::layer::command::allocate_command_buffers as *const ())
        }
        b"vkFreeCommandBuffers" => entry(crate::layer::command::free_command_buffers as *const ()),
        b"vkResetCommandBuffer" => entry(crate::layer::command::reset_command_buffer as *const ()),
        b"vkBeginCommandBuffer" => entry(crate::layer::command::begin_command_buffer as *const ()),
        b"vkEndCommandBuffer" => entry(crate::layer::command::end_command_buffer as *const ()),
        b"vkCmdBeginRenderPass" => entry(crate::layer::command::begin_render_pass as *const ()),
        b"vkCmdBeginRenderPass2" | b"vkCmdBeginRenderPass2KHR" => {
            entry(crate::layer::command::begin_render_pass2 as *const ())
        }
        b"vkCmdNextSubpass" => entry(crate::layer::command::next_subpass as *const ()),
        b"vkCmdNextSubpass2" | b"vkCmdNextSubpass2KHR" => {
            entry(crate::layer::command::next_subpass2 as *const ())
        }
        b"vkCmdEndRenderPass" => entry(crate::layer::command::end_render_pass as *const ()),
        b"vkCmdEndRenderPass2" | b"vkCmdEndRenderPass2KHR" => {
            entry(crate::layer::command::end_render_pass2 as *const ())
        }
        b"vkCmdBeginRendering" | b"vkCmdBeginRenderingKHR" => {
            entry(crate::layer::command::begin_rendering as *const ())
        }
        b"vkCmdEndRendering" | b"vkCmdEndRenderingKHR" => {
            entry(crate::layer::command::end_rendering as *const ())
        }
        b"vkCmdBindPipeline" => entry(crate::layer::command::bind_pipeline as *const ()),
        b"vkCmdBindDescriptorSets" => {
            entry(crate::layer::command::bind_descriptor_sets as *const ())
        }
        b"vkCmdBindVertexBuffers" => entry(crate::layer::command::bind_vertex_buffers as *const ()),
        b"vkCmdBindVertexBuffers2" | b"vkCmdBindVertexBuffers2EXT" => {
            entry(crate::layer::command::bind_vertex_buffers2 as *const ())
        }
        b"vkCmdBindIndexBuffer" => entry(crate::layer::command::bind_index_buffer as *const ()),
        b"vkCmdBindIndexBuffer2" | b"vkCmdBindIndexBuffer2KHR" => {
            entry(crate::layer::command::bind_index_buffer2 as *const ())
        }
        b"vkCmdPushConstants" => entry(crate::layer::command::push_constants as *const ()),
        b"vkCmdSetViewport" => entry(crate::layer::command::set_viewport as *const ()),
        b"vkCmdSetScissor" => entry(crate::layer::command::set_scissor as *const ()),
        b"vkCmdSetViewportWithCount" | b"vkCmdSetViewportWithCountEXT" => {
            entry(crate::layer::command::set_viewport_with_count as *const ())
        }
        b"vkCmdSetScissorWithCount" | b"vkCmdSetScissorWithCountEXT" => {
            entry(crate::layer::command::set_scissor_with_count as *const ())
        }
        b"vkCmdDraw" => entry(crate::layer::command::draw as *const ()),
        b"vkCmdDrawIndexed" => entry(crate::layer::command::draw_indexed as *const ()),
        b"vkCmdDrawIndirect" => entry(crate::layer::command::draw_indirect as *const ()),
        b"vkCmdDrawIndexedIndirect" => {
            entry(crate::layer::command::draw_indexed_indirect as *const ())
        }
        b"vkCmdDrawIndirectCount" | b"vkCmdDrawIndirectCountKHR" | b"vkCmdDrawIndirectCountAMD" => {
            entry(crate::layer::command::draw_indirect_count as *const ())
        }
        b"vkCmdDrawIndexedIndirectCount"
        | b"vkCmdDrawIndexedIndirectCountKHR"
        | b"vkCmdDrawIndexedIndirectCountAMD" => {
            entry(crate::layer::command::draw_indexed_indirect_count as *const ())
        }
        b"vkCmdDispatch" => entry(crate::layer::command::dispatch as *const ()),
        b"vkCmdDispatchIndirect" => entry(crate::layer::command::dispatch_indirect as *const ()),
        b"vkCmdCopyBuffer" => entry(crate::layer::command::copy_buffer as *const ()),
        b"vkCmdCopyBuffer2" | b"vkCmdCopyBuffer2KHR" => {
            entry(crate::layer::command::copy_buffer2 as *const ())
        }
        b"vkCmdCopyImage" => entry(crate::layer::command::copy_image as *const ()),
        b"vkCmdCopyImage2" | b"vkCmdCopyImage2KHR" => {
            entry(crate::layer::command::copy_image2 as *const ())
        }
        b"vkCmdBlitImage" => entry(crate::layer::command::blit_image as *const ()),
        b"vkCmdBlitImage2" | b"vkCmdBlitImage2KHR" => {
            entry(crate::layer::command::blit_image2 as *const ())
        }
        b"vkCmdResolveImage" => entry(crate::layer::command::resolve_image as *const ()),
        b"vkCmdResolveImage2" | b"vkCmdResolveImage2KHR" => {
            entry(crate::layer::command::resolve_image2 as *const ())
        }
        b"vkCmdClearAttachments" => entry(crate::layer::command::clear_attachments as *const ()),
        b"vkCmdClearColorImage" => entry(crate::layer::command::clear_color_image as *const ()),
        b"vkCmdClearDepthStencilImage" => {
            entry(crate::layer::command::clear_depth_stencil_image as *const ())
        }
        b"vkCmdFillBuffer" => entry(crate::layer::command::fill_buffer as *const ()),
        b"vkCmdUpdateBuffer" => entry(crate::layer::command::update_buffer as *const ()),
        b"vkCmdCopyBufferToImage" => {
            entry(crate::layer::command::copy_buffer_to_image as *const ())
        }
        b"vkCmdCopyBufferToImage2" | b"vkCmdCopyBufferToImage2KHR" => {
            entry(crate::layer::command::copy_buffer_to_image2 as *const ())
        }
        b"vkCmdCopyImageToBuffer" => {
            entry(crate::layer::command::copy_image_to_buffer as *const ())
        }
        b"vkCmdCopyImageToBuffer2" | b"vkCmdCopyImageToBuffer2KHR" => {
            entry(crate::layer::command::copy_image_to_buffer2 as *const ())
        }
        b"vkCmdPipelineBarrier" => entry(crate::layer::command::pipeline_barrier as *const ()),
        b"vkCmdPipelineBarrier2" | b"vkCmdPipelineBarrier2KHR" => {
            entry(crate::layer::command::pipeline_barrier2 as *const ())
        }
        b"vkCmdBeginDebugUtilsLabelEXT" => {
            entry(crate::layer::command::begin_debug_utils_label as *const ())
        }
        b"vkCmdEndDebugUtilsLabelEXT" => {
            entry(crate::layer::command::end_debug_utils_label as *const ())
        }
        b"vkCmdInsertDebugUtilsLabelEXT" => {
            entry(crate::layer::command::insert_debug_utils_label as *const ())
        }
        b"vkCmdDebugMarkerBeginEXT" => {
            entry(crate::layer::command::debug_marker_begin as *const ())
        }
        b"vkCmdDebugMarkerEndEXT" => entry(crate::layer::command::debug_marker_end as *const ()),
        b"vkCmdDebugMarkerInsertEXT" => {
            entry(crate::layer::command::debug_marker_insert as *const ())
        }
        b"vkCmdExecuteCommands" => entry(crate::layer::command::execute_commands as *const ()),
        b"vkCmdSetCullMode" | b"vkCmdSetCullModeEXT" => {
            entry(crate::layer::command::set_cull_mode as *const ())
        }
        b"vkCmdSetFrontFace" | b"vkCmdSetFrontFaceEXT" => {
            entry(crate::layer::command::set_front_face as *const ())
        }
        b"vkCmdSetPrimitiveTopology" | b"vkCmdSetPrimitiveTopologyEXT" => {
            entry(crate::layer::command::set_primitive_topology as *const ())
        }
        b"vkCmdSetPrimitiveRestartEnable" | b"vkCmdSetPrimitiveRestartEnableEXT" => {
            entry(crate::layer::command::set_primitive_restart_enable as *const ())
        }
        b"vkCmdSetPrimitiveRestartIndexEXT" => {
            entry(crate::layer::command::set_primitive_restart_index as *const ())
        }
        b"vkCmdSetDepthTestEnable" | b"vkCmdSetDepthTestEnableEXT" => {
            entry(crate::layer::command::set_depth_test_enable as *const ())
        }
        b"vkCmdSetDepthWriteEnable" | b"vkCmdSetDepthWriteEnableEXT" => {
            entry(crate::layer::command::set_depth_write_enable as *const ())
        }
        b"vkCmdSetDepthCompareOp" | b"vkCmdSetDepthCompareOpEXT" => {
            entry(crate::layer::command::set_depth_compare_op as *const ())
        }
        b"vkCmdSetDepthBoundsTestEnable" | b"vkCmdSetDepthBoundsTestEnableEXT" => {
            entry(crate::layer::command::set_depth_bounds_test_enable as *const ())
        }
        b"vkCmdSetDepthBounds" => entry(crate::layer::command::set_depth_bounds as *const ()),
        b"vkCmdSetDepthBias" => entry(crate::layer::command::set_depth_bias as *const ()),
        b"vkCmdSetDepthBiasEnable" | b"vkCmdSetDepthBiasEnableEXT" => {
            entry(crate::layer::command::set_depth_bias_enable as *const ())
        }
        b"vkCmdSetStencilTestEnable" | b"vkCmdSetStencilTestEnableEXT" => {
            entry(crate::layer::command::set_stencil_test_enable as *const ())
        }
        b"vkCmdSetStencilOp" | b"vkCmdSetStencilOpEXT" => {
            entry(crate::layer::command::set_stencil_op as *const ())
        }
        b"vkCmdSetStencilCompareMask" | b"vkCmdSetStencilCompareMaskEXT" => {
            entry(crate::layer::command::set_stencil_compare_mask as *const ())
        }
        b"vkCmdSetStencilWriteMask" | b"vkCmdSetStencilWriteMaskEXT" => {
            entry(crate::layer::command::set_stencil_write_mask as *const ())
        }
        b"vkCmdSetStencilReference" | b"vkCmdSetStencilReferenceEXT" => {
            entry(crate::layer::command::set_stencil_reference as *const ())
        }
        b"vkCmdSetRasterizerDiscardEnable" | b"vkCmdSetRasterizerDiscardEnableEXT" => {
            entry(crate::layer::command::set_rasterizer_discard_enable as *const ())
        }
        b"vkCmdSetBlendConstants" => entry(crate::layer::command::set_blend_constants as *const ()),
        b"vkCmdSetLogicOp" | b"vkCmdSetLogicOpEXT" => {
            entry(crate::layer::command::set_logic_op as *const ())
        }
        b"vkCmdSetLineWidth" => entry(crate::layer::command::set_line_width as *const ()),
        b"vkCmdSetColorWriteEnableEXT" => {
            entry(crate::layer::command::set_color_write_enable as *const ())
        }
        b"vkCmdDispatchBase" | b"vkCmdDispatchBaseKHR" => {
            entry(crate::layer::command::dispatch_base as *const ())
        }
        b"vkCmdDrawMeshTasksEXT" => entry(crate::layer::command::draw_mesh_tasks as *const ()),
        b"vkCmdDrawMeshTasksNV" => entry(crate::layer::command::draw_mesh_tasks_nv as *const ()),
        b"vkCmdDrawMeshTasksIndirectEXT" | b"vkCmdDrawMeshTasksIndirectNV" => {
            entry(crate::layer::command::draw_mesh_tasks_indirect as *const ())
        }
        b"vkCmdDrawMeshTasksIndirectCountEXT" | b"vkCmdDrawMeshTasksIndirectCountNV" => {
            entry(crate::layer::command::draw_mesh_tasks_indirect_count as *const ())
        }
        b"vkCmdPushDescriptorSetKHR" | b"vkCmdPushDescriptorSet" => {
            entry(crate::layer::command::push_descriptor_set as *const ())
        }
        b"vkCmdPushDescriptorSet2KHR" | b"vkCmdPushDescriptorSet2" => {
            entry(crate::layer::command::push_descriptor_set2 as *const ())
        }
        b"vkCmdPushDescriptorSetWithTemplate2KHR" | b"vkCmdPushDescriptorSetWithTemplate2" => {
            entry(crate::layer::command::push_descriptor_set_with_template2 as *const ())
        }
        b"vkCmdPushConstants2KHR" | b"vkCmdPushConstants2" => {
            entry(crate::layer::command::push_constants2 as *const ())
        }
        b"vkCmdEndRendering2KHR" | b"vkCmdEndRendering2EXT" => {
            entry(crate::layer::command::end_rendering2 as *const ())
        }
        b"vkCmdBindDescriptorSets2KHR" | b"vkCmdBindDescriptorSets2" => {
            entry(crate::layer::command::bind_descriptor_sets2 as *const ())
        }
        b"vkCreateRayTracingPipelinesKHR" => {
            entry(crate::layer::object::create_ray_tracing_pipelines as *const ())
        }
        b"vkCreateRayTracingPipelinesNV" => {
            entry(crate::layer::object::create_ray_tracing_pipelines_nv as *const ())
        }
        b"vkGetRayTracingShaderGroupHandlesKHR" => {
            entry(crate::layer::object::get_ray_tracing_shader_group_handles as *const ())
        }
        b"vkGetRayTracingShaderGroupHandlesNV" => {
            entry(crate::layer::object::get_ray_tracing_shader_group_handles_nv as *const ())
        }
        b"vkCompileDeferredNV" => entry(crate::layer::object::compile_deferred_nv as *const ()),
        b"vkGetRayTracingCaptureReplayShaderGroupHandlesKHR" => entry(
            crate::layer::object::get_ray_tracing_capture_replay_shader_group_handles as *const (),
        ),
        b"vkCreateAccelerationStructureKHR" => {
            entry(crate::layer::object::create_acceleration_structure as *const ())
        }
        b"vkDestroyAccelerationStructureKHR" => {
            entry(crate::layer::object::destroy_acceleration_structure as *const ())
        }
        b"vkGetAccelerationStructureDeviceAddressKHR" => {
            entry(crate::layer::object::get_acceleration_structure_device_address as *const ())
        }
        b"vkCreateAccelerationStructureNV" => {
            entry(crate::layer::object::create_acceleration_structure_nv as *const ())
        }
        b"vkDestroyAccelerationStructureNV" => {
            entry(crate::layer::object::destroy_acceleration_structure_nv as *const ())
        }
        b"vkGetAccelerationStructureMemoryRequirementsNV" => entry(
            crate::layer::object::get_acceleration_structure_memory_requirements_nv as *const (),
        ),
        b"vkBindAccelerationStructureMemoryNV" => {
            entry(crate::layer::object::bind_acceleration_structure_memory_nv as *const ())
        }
        b"vkGetAccelerationStructureHandleNV" => {
            entry(crate::layer::object::get_acceleration_structure_handle_nv as *const ())
        }
        b"vkGetBufferDeviceAddress"
        | b"vkGetBufferDeviceAddressKHR"
        | b"vkGetBufferDeviceAddressEXT" => {
            entry(crate::layer::object::get_buffer_device_address as *const ())
        }
        b"vkGetImageViewHandleNVX" => {
            entry(crate::layer::object::get_image_view_handle_nvx as *const ())
        }
        b"vkGetImageViewHandle64NVX" => {
            entry(crate::layer::object::get_image_view_handle64_nvx as *const ())
        }
        b"vkGetImageViewAddressNVX" => {
            entry(crate::layer::object::get_image_view_address_nvx as *const ())
        }
        b"vkGetDeviceCombinedImageSamplerIndexNVX" => {
            entry(crate::layer::object::get_device_combined_image_sampler_index_nvx as *const ())
        }
        b"vkGetDeviceInternalHandleNV" => {
            entry(crate::layer::internal_handle::get_device_internal_handle_nv as *const ())
        }
        b"vkGetQueueInternalHandleNV" => {
            entry(crate::layer::internal_handle::get_queue_internal_handle_nv as *const ())
        }
        b"vkGetCommandBufferInternalHandleNV" => {
            entry(crate::layer::internal_handle::get_command_buffer_internal_handle_nv as *const ())
        }
        b"vkGetDeviceFaultInfoEXT" => {
            entry(crate::layer::fault::get_device_fault_info_ext as *const ())
        }
        b"vkGetDeviceFaultReportsKHR" => {
            entry(crate::layer::fault::get_device_fault_reports_khr as *const ())
        }
        b"vkGetDeviceFaultDebugInfoKHR" => {
            entry(crate::layer::fault::get_device_fault_debug_info_khr as *const ())
        }
        b"vkSetSwapchainPresentTimingQueueSizeEXT" => entry(
            crate::layer::present_timing::set_swapchain_present_timing_queue_size as *const (),
        ),
        b"vkGetSwapchainTimingPropertiesEXT" => {
            entry(crate::layer::present_timing::get_swapchain_timing_properties as *const ())
        }
        b"vkGetSwapchainTimeDomainPropertiesEXT" => {
            entry(crate::layer::present_timing::get_swapchain_time_domain_properties as *const ())
        }
        b"vkGetPastPresentationTimingEXT" => {
            entry(crate::layer::present_timing::get_past_presentation_timing as *const ())
        }
        b"vkBuildAccelerationStructuresKHR" => {
            entry(crate::layer::object::build_acceleration_structures as *const ())
        }
        b"vkCopyAccelerationStructureKHR" => {
            entry(crate::layer::object::copy_acceleration_structure as *const ())
        }
        b"vkCopyAccelerationStructureToMemoryKHR" => {
            entry(crate::layer::object::copy_acceleration_structure_to_memory as *const ())
        }
        b"vkCopyMemoryToAccelerationStructureKHR" => {
            entry(crate::layer::object::copy_memory_to_acceleration_structure as *const ())
        }
        b"vkWriteAccelerationStructuresPropertiesKHR" => {
            entry(crate::layer::object::write_acceleration_structures_properties as *const ())
        }
        b"vkWriteMicromapsPropertiesEXT" | b"vkWriteMicromapsPropertiesKHR" => {
            entry(crate::layer::object::write_micromaps_properties as *const ())
        }
        b"vkCmdBuildAccelerationStructuresKHR" => {
            entry(crate::layer::command::build_acceleration_structures as *const ())
        }
        b"vkCmdBuildAccelerationStructuresIndirectKHR" => {
            entry(crate::layer::command::build_acceleration_structures_indirect as *const ())
        }
        b"vkCmdCopyAccelerationStructureKHR" => {
            entry(crate::layer::command::copy_acceleration_structure as *const ())
        }
        b"vkCmdCopyAccelerationStructureToMemoryKHR" => {
            entry(crate::layer::command::copy_acceleration_structure_to_memory as *const ())
        }
        b"vkCmdCopyMemoryToAccelerationStructureKHR" => {
            entry(crate::layer::command::copy_memory_to_acceleration_structure as *const ())
        }
        b"vkCreateOpticalFlowSessionNV" => {
            entry(crate::layer::object::create_optical_flow_session as *const ())
        }
        b"vkDestroyOpticalFlowSessionNV" => {
            entry(crate::layer::object::destroy_optical_flow_session as *const ())
        }
        b"vkCreateVideoSessionKHR" => {
            entry(crate::layer::object::create_video_session as *const ())
        }
        b"vkDestroyVideoSessionKHR" => {
            entry(crate::layer::object::destroy_video_session as *const ())
        }
        b"vkCreateGpaSessionAMD" => entry(crate::layer::gpa::create_gpa_session as *const ()),
        b"vkDestroyGpaSessionAMD" => entry(crate::layer::gpa::destroy_gpa_session as *const ()),
        b"vkSetGpaDeviceClockModeAMD" => {
            entry(crate::layer::gpa::set_gpa_device_clock_mode as *const ())
        }
        b"vkGetGpaDeviceClockInfoAMD" => {
            entry(crate::layer::gpa::get_gpa_device_clock_info as *const ())
        }
        b"vkGetGpaSessionStatusAMD" => {
            entry(crate::layer::gpa::get_gpa_session_status as *const ())
        }
        b"vkGetGpaSessionResultsAMD" => {
            entry(crate::layer::gpa::get_gpa_session_results as *const ())
        }
        b"vkResetGpaSessionAMD" => entry(crate::layer::gpa::reset_gpa_session as *const ()),
        b"vkCmdBeginGpaSessionAMD" => entry(crate::layer::gpa::cmd_begin_gpa_session as *const ()),
        b"vkCmdEndGpaSessionAMD" => entry(crate::layer::gpa::cmd_end_gpa_session as *const ()),
        b"vkCmdBeginGpaSampleAMD" => entry(crate::layer::gpa::cmd_begin_gpa_sample as *const ()),
        b"vkCmdEndGpaSampleAMD" => entry(crate::layer::gpa::cmd_end_gpa_sample as *const ()),
        b"vkCmdCopyGpaSessionResultsAMD" => {
            entry(crate::layer::gpa::cmd_copy_gpa_session_results as *const ())
        }
        b"vkCreateVideoSessionParametersKHR" => {
            entry(crate::layer::object::create_video_session_parameters as *const ())
        }
        b"vkUpdateVideoSessionParametersKHR" => {
            entry(crate::layer::object::update_video_session_parameters as *const ())
        }
        b"vkDestroyVideoSessionParametersKHR" => {
            entry(crate::layer::object::destroy_video_session_parameters as *const ())
        }
        b"vkCmdBeginVideoCodingKHR" => {
            entry(crate::layer::command::begin_video_coding as *const ())
        }
        b"vkCmdControlVideoCodingKHR" => {
            entry(crate::layer::command::control_video_coding as *const ())
        }
        b"vkCmdDecodeVideoKHR" => entry(crate::layer::command::decode_video as *const ()),
        b"vkCmdEncodeVideoKHR" => entry(crate::layer::command::encode_video as *const ()),
        b"vkCmdEndVideoCodingKHR" => entry(crate::layer::command::end_video_coding as *const ()),
        b"vkBindOpticalFlowSessionImageNV" => {
            entry(crate::layer::object::bind_optical_flow_session_image as *const ())
        }
        b"vkCreateMicromapEXT" | b"vkCreateMicromapKHR" => {
            entry(crate::layer::object::create_micromap as *const ())
        }
        b"vkDestroyMicromapEXT" | b"vkDestroyMicromapKHR" => {
            entry(crate::layer::object::destroy_micromap as *const ())
        }
        b"vkBuildMicromapsEXT" | b"vkBuildMicromapsKHR" => {
            entry(crate::layer::object::build_micromaps as *const ())
        }
        b"vkCopyMicromapEXT" | b"vkCopyMicromapKHR" => {
            entry(crate::layer::object::copy_micromap as *const ())
        }
        b"vkCopyMicromapToMemoryEXT" | b"vkCopyMicromapToMemoryKHR" => {
            entry(crate::layer::object::copy_micromap_to_memory as *const ())
        }
        b"vkCopyMemoryToMicromapEXT" | b"vkCopyMemoryToMicromapKHR" => {
            entry(crate::layer::object::copy_memory_to_micromap as *const ())
        }
        b"vkCmdBuildMicromapsEXT" | b"vkCmdBuildMicromapsKHR" => {
            entry(crate::layer::command::build_micromaps as *const ())
        }
        b"vkCmdCopyMicromapEXT" | b"vkCmdCopyMicromapKHR" => {
            entry(crate::layer::command::copy_micromap as *const ())
        }
        b"vkCmdCopyMicromapToMemoryEXT" | b"vkCmdCopyMicromapToMemoryKHR" => {
            entry(crate::layer::command::copy_micromap_to_memory as *const ())
        }
        b"vkCmdCopyMemoryToMicromapEXT" | b"vkCmdCopyMemoryToMicromapKHR" => {
            entry(crate::layer::command::copy_memory_to_micromap as *const ())
        }
        b"vkCmdWriteMicromapsPropertiesEXT" | b"vkCmdWriteMicromapsPropertiesKHR" => {
            entry(crate::layer::command::write_micromaps_properties as *const ())
        }
        b"vkCmdTraceRaysIndirectKHR" => {
            entry(crate::layer::command::trace_rays_indirect as *const ())
        }
        b"vkCmdTraceRaysIndirect2KHR" => {
            entry(crate::layer::command::trace_rays_indirect2 as *const ())
        }
        b"vkCmdTraceRaysKHR" => entry(crate::layer::command::trace_rays as *const ()),
        b"vkCmdTraceRaysNV" => entry(crate::layer::command::trace_rays_nv as *const ()),
        b"vkCmdBuildAccelerationStructureNV" => {
            entry(crate::layer::command::build_acceleration_structure_nv as *const ())
        }
        b"vkCmdCopyAccelerationStructureNV" => {
            entry(crate::layer::command::copy_acceleration_structure_nv as *const ())
        }
        b"vkCmdWriteAccelerationStructuresPropertiesNV" => {
            entry(crate::layer::command::write_acceleration_structures_properties_nv as *const ())
        }
        b"vkCmdBindPipelineShaderGroupNV" => {
            entry(crate::layer::command::bind_pipeline_shader_group_nv as *const ())
        }
        b"vkCmdPreprocessGeneratedCommandsEXT" => {
            entry(crate::layer::command::preprocess_generated_commands_ext as *const ())
        }
        b"vkCmdExecuteGeneratedCommandsEXT" => {
            entry(crate::layer::command::execute_generated_commands_ext as *const ())
        }
        b"vkCmdUpdatePipelineIndirectBufferNV" => {
            entry(crate::layer::command::update_pipeline_indirect_buffer_nv as *const ())
        }
        b"vkCmdPreprocessGeneratedCommandsNV" => {
            entry(crate::layer::command::preprocess_generated_commands_nv as *const ())
        }
        b"vkCmdExecuteGeneratedCommandsNV" => {
            entry(crate::layer::command::execute_generated_commands_nv as *const ())
        }
        b"vkCreateCommandPool" => entry(crate::layer::object::create_command_pool as *const ()),
        b"vkDestroyCommandPool" => entry(crate::layer::object::destroy_command_pool as *const ()),
        b"vkCreateQueryPool" => entry(crate::layer::object::create_query_pool as *const ()),
        b"vkDestroyQueryPool" => entry(crate::layer::object::destroy_query_pool as *const ()),
        b"vkGetQueryPoolResults" => {
            entry(crate::layer::object::get_query_pool_results as *const ())
        }
        b"vkResetQueryPool" | b"vkResetQueryPoolEXT" => {
            entry(crate::layer::event::reset_query_pool as *const ())
        }
        b"vkCmdResetQueryPool" => entry(crate::layer::command::reset_query_pool as *const ()),
        b"vkCmdBeginQuery" => entry(crate::layer::command::begin_query as *const ()),
        b"vkCmdBeginQueryIndexedEXT" => {
            entry(crate::layer::command::begin_query_indexed as *const ())
        }
        b"vkCmdEndQuery" => entry(crate::layer::command::end_query as *const ()),
        b"vkCmdEndQueryIndexedEXT" => entry(crate::layer::command::end_query_indexed as *const ()),
        b"vkCmdWriteTimestamp" => entry(crate::layer::command::write_timestamp as *const ()),
        b"vkCmdWriteTimestamp2" | b"vkCmdWriteTimestamp2KHR" => {
            entry(crate::layer::command::write_timestamp2 as *const ())
        }
        b"vkCmdCopyQueryPoolResults" => {
            entry(crate::layer::command::copy_query_pool_results as *const ())
        }
        b"vkCmdSetEvent" => entry(crate::layer::command::set_event as *const ()),
        b"vkCmdSetEvent2" | b"vkCmdSetEvent2KHR" => {
            entry(crate::layer::command::set_event2 as *const ())
        }
        b"vkCmdResetEvent" => entry(crate::layer::command::reset_event as *const ()),
        b"vkCmdResetEvent2" | b"vkCmdResetEvent2KHR" => {
            entry(crate::layer::command::reset_event2 as *const ())
        }
        b"vkCmdWaitEvents" => entry(crate::layer::command::wait_events as *const ()),
        b"vkCmdWaitEvents2" | b"vkCmdWaitEvents2KHR" => {
            entry(crate::layer::command::wait_events2 as *const ())
        }
        b"vkResetCommandPool" => entry(crate::layer::command::reset_command_pool as *const ()),
        b"vkCreateEvent" => entry(crate::layer::object::create_event as *const ()),
        b"vkDestroyEvent" => entry(crate::layer::object::destroy_event as *const ()),
        b"vkCmdSetDepthBias2EXT" => entry(crate::layer::command::set_depth_bias2 as *const ()),
        b"vkCmdSetAlphaToCoverageEnableEXT" => {
            entry(crate::layer::command::set_alpha_to_coverage_enable as *const ())
        }
        b"vkCmdSetColorBlendEnableEXT" => {
            entry(crate::layer::command::set_color_blend_enable as *const ())
        }
        b"vkCmdSetColorBlendEquationEXT" => {
            entry(crate::layer::command::set_color_blend_equation as *const ())
        }
        b"vkCmdSetLogicOpEnableEXT" => {
            entry(crate::layer::command::set_logic_op_enable as *const ())
        }
        b"vkCmdSetPatchControlPointsEXT" => {
            entry(crate::layer::command::set_patch_control_points as *const ())
        }
        b"vkCmdSetTessellationDomainOriginEXT" => {
            entry(crate::layer::command::set_tessellation_domain_origin as *const ())
        }
        b"vkCmdSetDepthClipEnableEXT" => {
            entry(crate::layer::command::set_depth_clip_enable as *const ())
        }
        b"vkCmdSetDepthClipNegativeOneToOneEXT" => {
            entry(crate::layer::command::set_depth_clip_negative_one_to_one as *const ())
        }
        b"vkCmdSetLineStipple" | b"vkCmdSetLineStippleEXT" | b"vkCmdSetLineStippleKHR" => {
            entry(crate::layer::command::set_line_stipple as *const ())
        }
        b"vkCmdSetAlphaToOneEnableEXT" => {
            entry(crate::layer::command::set_alpha_to_one_enable as *const ())
        }
        b"vkCmdDrawMultiEXT" => entry(crate::layer::command::draw_multi as *const ()),
        b"vkCmdDrawMultiIndexedEXT" => {
            entry(crate::layer::command::draw_multi_indexed as *const ())
        }
        b"vkCmdWriteBufferMarkerAMD" => {
            entry(crate::layer::command::write_buffer_marker as *const ())
        }
        b"vkCmdWriteBufferMarker2AMD" => {
            entry(crate::layer::command::write_buffer_marker2 as *const ())
        }
        b"vkCmdSetPolygonModeEXT" => entry(crate::layer::command::set_polygon_mode as *const ()),
        b"vkCmdSetRasterizationSamplesEXT" => {
            entry(crate::layer::command::set_rasterization_samples as *const ())
        }
        b"vkCmdSetSampleMaskEXT" => entry(crate::layer::command::set_sample_mask as *const ()),
        b"vkCmdSetColorWriteMaskEXT" => {
            entry(crate::layer::command::set_color_write_mask as *const ())
        }
        b"vkCmdSetVertexInputEXT" => entry(crate::layer::command::set_vertex_input as *const ()),
        b"vkCmdSetProvokingVertexModeEXT" => {
            entry(crate::layer::command::set_provoking_vertex_mode as *const ())
        }
        b"vkCmdSetLineRasterizationModeEXT" => {
            entry(crate::layer::command::set_line_rasterization_mode as *const ())
        }
        b"vkCmdSetLineStippleEnableEXT" => {
            entry(crate::layer::command::set_line_stipple_enable as *const ())
        }
        b"vkCmdSetSampleLocationsEXT" => {
            entry(crate::layer::command::set_sample_locations as *const ())
        }
        b"vkCmdSetDepthClampEnableEXT" => {
            entry(crate::layer::command::set_depth_clamp_enable as *const ())
        }
        b"vkCmdSetRasterizationStreamEXT" => {
            entry(crate::layer::command::set_rasterization_stream as *const ())
        }
        b"vkCmdSetConservativeRasterizationModeEXT" => {
            entry(crate::layer::command::set_conservative_rasterization_mode as *const ())
        }
        b"vkCmdSetExtraPrimitiveOverestimationSizeEXT" => {
            entry(crate::layer::command::set_extra_primitive_overestimation_size as *const ())
        }
        b"vkCmdSetSampleLocationsEnableEXT" => {
            entry(crate::layer::command::set_sample_locations_enable as *const ())
        }
        b"vkCmdSetColorBlendAdvancedEXT" => {
            entry(crate::layer::command::set_color_blend_advanced as *const ())
        }
        b"vkCmdSetRenderingAttachmentLocationsKHR" | b"vkCmdSetRenderingAttachmentLocations" => {
            entry(crate::layer::command::set_rendering_attachment_locations as *const ())
        }
        b"vkCmdSetRenderingInputAttachmentIndicesKHR"
        | b"vkCmdSetRenderingInputAttachmentIndices" => {
            entry(crate::layer::command::set_rendering_input_attachment_indices as *const ())
        }
        b"vkCmdSetFragmentShadingRateKHR" => {
            entry(crate::layer::command::set_fragment_shading_rate as *const ())
        }
        b"vkCmdSetDeviceMask" | b"vkCmdSetDeviceMaskKHR" => {
            entry(crate::layer::command::set_device_mask as *const ())
        }
        b"vkCmdSetRayTracingPipelineStackSizeKHR" => {
            entry(crate::layer::command::set_ray_tracing_pipeline_stack_size as *const ())
        }
        b"vkCmdWriteAccelerationStructuresPropertiesKHR" => {
            entry(crate::layer::command::write_acceleration_structures_properties as *const ())
        }
        b"vkCmdBindIndexBuffer3KHR" => {
            entry(crate::layer::command::bind_index_buffer3 as *const ())
        }
        b"vkCmdBindVertexBuffers3KHR" => {
            entry(crate::layer::command::bind_vertex_buffers3 as *const ())
        }
        b"vkCmdBindTransformFeedbackBuffers2EXT" => {
            entry(crate::layer::command::bind_transform_feedback_buffers2 as *const ())
        }
        b"vkCmdBeginTransformFeedback2EXT" => {
            entry(crate::layer::command::begin_transform_feedback2 as *const ())
        }
        b"vkCmdEndTransformFeedback2EXT" => {
            entry(crate::layer::command::end_transform_feedback2 as *const ())
        }
        b"vkCmdDrawIndirectByteCount2EXT" => {
            entry(crate::layer::command::draw_indirect_byte_count2 as *const ())
        }
        b"vkCmdCopyMemoryKHR" => entry(crate::layer::command::copy_memory as *const ()),
        b"vkCmdCopyMemoryToImageKHR" => {
            entry(crate::layer::command::copy_memory_to_image as *const ())
        }
        b"vkCmdCopyImageToMemoryKHR" => {
            entry(crate::layer::command::copy_image_to_memory as *const ())
        }
        b"vkCmdCopyMemoryIndirectKHR" => {
            entry(crate::layer::command::copy_memory_indirect_khr as *const ())
        }
        b"vkCmdCopyMemoryIndirectNV" => {
            entry(crate::layer::command::copy_memory_indirect_nv as *const ())
        }
        b"vkCmdCopyMemoryToImageIndirectKHR" => {
            entry(crate::layer::command::copy_memory_to_image_indirect_khr as *const ())
        }
        b"vkCmdCopyMemoryToImageIndirectNV" => {
            entry(crate::layer::command::copy_memory_to_image_indirect_nv as *const ())
        }
        b"vkCmdDecompressMemoryNV" => {
            entry(crate::layer::command::decompress_memory_nv as *const ())
        }
        b"vkCmdDecompressMemoryIndirectCountNV" => {
            entry(crate::layer::command::decompress_memory_indirect_count_nv as *const ())
        }
        b"vkCmdDecompressMemoryEXT" => {
            entry(crate::layer::command::decompress_memory_ext as *const ())
        }
        b"vkCmdDecompressMemoryIndirectCountEXT" => {
            entry(crate::layer::command::decompress_memory_indirect_count_ext as *const ())
        }
        b"vkCmdSetPerformanceMarkerINTEL" => {
            entry(crate::layer::command::set_performance_marker_intel as *const ())
        }
        b"vkCmdSetPerformanceOverrideINTEL" => {
            entry(crate::layer::command::set_performance_override_intel as *const ())
        }
        b"vkCmdSetPerformanceStreamMarkerINTEL" => {
            entry(crate::layer::command::set_performance_stream_marker_intel as *const ())
        }
        b"vkCmdConvertCooperativeVectorMatrixEXT" | b"vkCmdConvertCooperativeVectorMatrixNV" => {
            entry(crate::layer::command::convert_cooperative_vector_matrix as *const ())
        }
        b"vkCmdCopyQueryPoolResultsToMemoryKHR" => {
            entry(crate::layer::command::copy_query_pool_results_to_memory as *const ())
        }
        b"vkCmdOpticalFlowExecuteNV" => {
            entry(crate::layer::object::optical_flow_execute as *const ())
        }
        b"vkCreateCudaModuleNV" => entry(crate::layer::object::create_cuda_module as *const ()),
        b"vkDestroyCudaModuleNV" => entry(crate::layer::object::destroy_cuda_module as *const ()),
        b"vkCreateCudaFunctionNV" => entry(crate::layer::object::create_cuda_function as *const ()),
        b"vkDestroyCudaFunctionNV" => {
            entry(crate::layer::object::destroy_cuda_function as *const ())
        }
        b"vkCmdCudaLaunchKernelNV" => entry(crate::layer::command::cuda_launch_kernel as *const ()),
        b"vkCreateCuModuleNVX" => entry(crate::layer::object::create_cu_module_nvx as *const ()),
        b"vkDestroyCuModuleNVX" => entry(crate::layer::object::destroy_cu_module_nvx as *const ()),
        b"vkCreateCuFunctionNVX" => {
            entry(crate::layer::object::create_cu_function_nvx as *const ())
        }
        b"vkDestroyCuFunctionNVX" => {
            entry(crate::layer::object::destroy_cu_function_nvx as *const ())
        }
        b"vkCmdCuLaunchKernelNVX" => {
            entry(crate::layer::command::cu_launch_kernel_nvx as *const ())
        }
        b"vkCreateTensorARM" => entry(crate::layer::object::create_tensor as *const ()),
        b"vkDestroyTensorARM" => entry(crate::layer::object::destroy_tensor as *const ()),
        b"vkCreateTensorViewARM" => entry(crate::layer::object::create_tensor_view as *const ()),
        b"vkDestroyTensorViewARM" => entry(crate::layer::object::destroy_tensor_view as *const ()),
        b"vkBindTensorMemoryARM" => entry(crate::layer::object::bind_tensor_memory as *const ()),
        b"vkCmdCopyTensorARM" => entry(crate::layer::command::copy_tensor as *const ()),
        b"vkCreateDataGraphPipelinesARM" => {
            entry(crate::layer::object::create_data_graph_pipelines as *const ())
        }
        b"vkCreateDataGraphPipelineSessionARM" => {
            entry(crate::layer::object::create_data_graph_pipeline_session as *const ())
        }
        b"vkDestroyDataGraphPipelineSessionARM" => {
            entry(crate::layer::object::destroy_data_graph_pipeline_session as *const ())
        }
        b"vkBindDataGraphPipelineSessionMemoryARM" => {
            entry(crate::layer::object::bind_data_graph_pipeline_session_memory as *const ())
        }
        b"vkCmdDispatchDataGraphARM" => {
            entry(crate::layer::command::dispatch_data_graph_arm as *const ())
        }
        b"vkCmdDispatchIndirect2KHR" => {
            entry(crate::layer::command::dispatch_indirect2 as *const ())
        }
        b"vkCmdDrawIndirect2KHR" => entry(crate::layer::command::draw_indirect2 as *const ()),
        b"vkCmdDrawIndexedIndirect2KHR" => {
            entry(crate::layer::command::draw_indexed_indirect2 as *const ())
        }
        b"vkCmdDrawIndirectCount2KHR" => {
            entry(crate::layer::command::draw_indirect_count2 as *const ())
        }
        b"vkCmdDrawIndexedIndirectCount2KHR" => {
            entry(crate::layer::command::draw_indexed_indirect_count2 as *const ())
        }
        b"vkCmdDrawMeshTasksIndirect2EXT" => {
            entry(crate::layer::command::draw_mesh_tasks_indirect2 as *const ())
        }
        b"vkCmdDrawMeshTasksIndirectCount2EXT" => {
            entry(crate::layer::command::draw_mesh_tasks_indirect_count2 as *const ())
        }
        b"vkCmdFillMemoryKHR" => entry(crate::layer::command::fill_memory as *const ()),
        b"vkCmdUpdateMemoryKHR" => entry(crate::layer::command::update_memory as *const ()),
        b"vkCmdBeginConditionalRendering2EXT" => {
            entry(crate::layer::command::begin_conditional_rendering2 as *const ())
        }
        b"vkCmdWriteMarkerToMemoryAMD" => {
            entry(crate::layer::command::write_marker_to_memory as *const ())
        }
        b"vkCreateAccelerationStructure2KHR" => {
            entry(crate::layer::object::create_acceleration_structure2 as *const ())
        }
        b"vkCmdBeginConditionalRenderingEXT" => {
            entry(crate::layer::command::begin_conditional_rendering as *const ())
        }
        b"vkCmdEndConditionalRenderingEXT" => {
            entry(crate::layer::command::end_conditional_rendering as *const ())
        }
        b"vkCmdSetDiscardRectangleEXT" => {
            entry(crate::layer::command::set_discard_rectangle as *const ())
        }
        b"vkCmdSetDiscardRectangleEnableEXT" => {
            entry(crate::layer::command::set_discard_rectangle_enable as *const ())
        }
        b"vkCmdSetDiscardRectangleModeEXT" => {
            entry(crate::layer::command::set_discard_rectangle_mode as *const ())
        }
        b"vkCmdSetExclusiveScissorNV" => {
            entry(crate::layer::command::set_exclusive_scissor as *const ())
        }
        b"vkCmdSetExclusiveScissorEnableNV" => {
            entry(crate::layer::command::set_exclusive_scissor_enable as *const ())
        }
        b"vkCmdSetViewportWScalingNV" => {
            entry(crate::layer::command::set_viewport_w_scaling as *const ())
        }
        b"vkCmdSetViewportWScalingEnableNV" => {
            entry(crate::layer::command::set_viewport_w_scaling_enable as *const ())
        }
        b"vkCmdSetCoarseSampleOrderNV" => {
            entry(crate::layer::command::set_coarse_sample_order as *const ())
        }
        b"vkCmdSetCoverageModulationTableNV" => {
            entry(crate::layer::command::set_coverage_modulation_table as *const ())
        }
        b"vkCmdSetCoverageModulationModeNV" => {
            entry(crate::layer::command::set_coverage_modulation_mode as *const ())
        }
        b"vkCmdSetCoverageModulationTableEnableNV" => {
            entry(crate::layer::command::set_coverage_modulation_table_enable as *const ())
        }
        b"vkCmdSetCoverageReductionModeNV" => {
            entry(crate::layer::command::set_coverage_reduction_mode as *const ())
        }
        b"vkCmdSetDepthClampRangeEXT" => {
            entry(crate::layer::command::set_depth_clamp_range as *const ())
        }
        b"vkCmdSetViewportSwizzleNV" => {
            entry(crate::layer::command::set_viewport_swizzle as *const ())
        }
        b"vkCmdSetCoverageToColorEnableNV" => {
            entry(crate::layer::command::set_coverage_to_color_enable as *const ())
        }
        b"vkCmdSetCoverageToColorLocationNV" => {
            entry(crate::layer::command::set_coverage_to_color_location as *const ())
        }
        b"vkCmdSetShadingRateImageEnableNV" => {
            entry(crate::layer::command::set_shading_rate_image_enable as *const ())
        }
        b"vkCmdSetViewportShadingRatePaletteNV" => {
            entry(crate::layer::command::set_viewport_shading_rate_palette as *const ())
        }
        b"vkCmdSetFragmentShadingRateEnumNV" => {
            entry(crate::layer::command::set_fragment_shading_rate_enum as *const ())
        }
        b"vkCmdSetRepresentativeFragmentTestEnableNV" => {
            entry(crate::layer::command::set_representative_fragment_test_enable as *const ())
        }
        b"vkCmdSetAttachmentFeedbackLoopEnableEXT" => {
            entry(crate::layer::command::set_attachment_feedback_loop_enable as *const ())
        }
        b"vkCmdSetComputeOccupancyPriorityNV" => {
            entry(crate::layer::scheduling::set_compute_occupancy_priority as *const ())
        }
        b"vkCmdSetDispatchParametersARM" => {
            entry(crate::layer::scheduling::set_dispatch_parameters as *const ())
        }
        b"vkCmdBindShadingRateImageNV" => {
            entry(crate::layer::command::bind_shading_rate_image as *const ())
        }
        b"vkGetDescriptorSetLayoutSizeEXT" => {
            entry(crate::layer::object::get_descriptor_set_layout_size as *const ())
        }
        b"vkGetDescriptorSetLayoutBindingOffsetEXT" => {
            entry(crate::layer::object::get_descriptor_set_layout_binding_offset as *const ())
        }
        b"vkGetDescriptorEXT" => entry(crate::layer::object::get_descriptor as *const ()),
        b"vkTransitionImageLayout" | b"vkTransitionImageLayoutEXT" => {
            entry(crate::layer::hostimage::transition_image_layout as *const ())
        }
        b"vkCopyMemoryToImage" | b"vkCopyMemoryToImageEXT" => {
            entry(crate::layer::hostimage::copy_memory_to_image as *const ())
        }
        b"vkCopyImageToMemory" | b"vkCopyImageToMemoryEXT" => {
            entry(crate::layer::hostimage::copy_image_to_memory as *const ())
        }
        b"vkCopyImageToImage" | b"vkCopyImageToImageEXT" => {
            entry(crate::layer::hostimage::copy_image_to_image as *const ())
        }
        b"vkCmdBindDescriptorBuffersEXT" => {
            entry(crate::layer::command::bind_descriptor_buffers as *const ())
        }
        b"vkCmdSetDescriptorBufferOffsetsEXT" => {
            entry(crate::layer::command::set_descriptor_buffer_offsets as *const ())
        }
        b"vkCmdSetDescriptorBufferOffsets2EXT" => {
            entry(crate::layer::command::set_descriptor_buffer_offsets2 as *const ())
        }
        b"vkCmdBindDescriptorBufferEmbeddedSamplersEXT" => {
            entry(crate::layer::command::bind_descriptor_buffer_embedded_samplers as *const ())
        }
        b"vkCmdBindDescriptorBufferEmbeddedSamplers2EXT" => {
            entry(crate::layer::command::bind_descriptor_buffer_embedded_samplers2 as *const ())
        }
        b"vkCmdBindResourceHeapEXT" => {
            entry(crate::layer::command::bind_resource_heap as *const ())
        }
        b"vkCmdBindSamplerHeapEXT" => entry(crate::layer::command::bind_sampler_heap as *const ()),
        b"vkCmdPushDataEXT" => entry(crate::layer::command::push_data as *const ()),
        b"vkCmdBeginCustomResolveEXT" => {
            entry(crate::layer::command::begin_custom_resolve as *const ())
        }
        b"vkCmdBindTransformFeedbackBuffersEXT" => {
            entry(crate::layer::command::bind_transform_feedback_buffers as *const ())
        }
        b"vkCmdBeginTransformFeedbackEXT" => {
            entry(crate::layer::command::begin_transform_feedback as *const ())
        }
        b"vkCmdEndTransformFeedbackEXT" => {
            entry(crate::layer::command::end_transform_feedback as *const ())
        }
        b"vkCmdDrawIndirectByteCountEXT" => {
            entry(crate::layer::command::draw_indirect_byte_count as *const ())
        }
        b"vkWriteResourceDescriptorsEXT" => {
            entry(crate::layer::object::write_resource_descriptors as *const ())
        }
        b"vkWriteSamplerDescriptorsEXT" => {
            entry(crate::layer::object::write_sampler_descriptors as *const ())
        }
        b"vkRegisterCustomBorderColorEXT" => {
            entry(crate::layer::object::register_custom_border_color as *const ())
        }
        b"vkUnregisterCustomBorderColorEXT" => {
            entry(crate::layer::object::unregister_custom_border_color as *const ())
        }
        b"vkQueueSubmit" => entry(crate::layer::queue::submit as *const ()),
        b"vkQueueBindSparse" => entry(crate::layer::queue::bind_sparse as *const ()),
        b"vkQueueSubmit2" | b"vkQueueSubmit2KHR" => {
            entry(crate::layer::queue::submit2 as *const ())
        }
        b"vkQueueWaitIdle" => entry(crate::layer::wait::queue_wait_idle as *const ()),
        b"vkDeviceWaitIdle" => entry(crate::layer::wait::device_wait_idle as *const ()),
        b"vkCreateFence" => entry(crate::layer::wait::create_fence as *const ()),
        b"vkDestroyFence" => entry(crate::layer::wait::destroy_fence as *const ()),
        b"vkWaitForFences" => entry(crate::layer::wait::wait_for_fences as *const ()),
        b"vkResetFences" => entry(crate::layer::wait::reset_fences as *const ()),
        b"vkGetFenceStatus" => entry(crate::layer::wait::get_fence_status as *const ()),
        b"vkGetEventStatus" => entry(crate::layer::wait::get_event_status as *const ()),
        b"vkWaitForEvents" => entry(crate::layer::event::wait_for_events as *const ()),
        b"vkGetSemaphoreCounterValue" | b"vkGetSemaphoreCounterValueKHR" => {
            entry(crate::layer::wait::get_semaphore_counter_value as *const ())
        }
        b"vkGetSemaphoreWin32HandleKHR" => {
            entry(crate::layer::external::get_semaphore_win32_handle as *const ())
        }
        b"vkGetSemaphoreFdKHR" => entry(crate::layer::external::get_semaphore_fd as *const ()),
        b"vkImportSemaphoreWin32HandleKHR" => {
            entry(crate::layer::external::import_semaphore_win32_handle as *const ())
        }
        b"vkImportSemaphoreFdKHR" => {
            entry(crate::layer::external::import_semaphore_fd as *const ())
        }
        b"vkGetFenceWin32HandleKHR" => {
            entry(crate::layer::external::get_fence_win32_handle as *const ())
        }
        b"vkGetFenceFdKHR" => entry(crate::layer::external::get_fence_fd as *const ()),
        b"vkImportFenceWin32HandleKHR" => {
            entry(crate::layer::external::import_fence_win32_handle as *const ())
        }
        b"vkImportFenceFdKHR" => entry(crate::layer::external::import_fence_fd as *const ()),
        b"vkSignalSemaphore" | b"vkSignalSemaphoreKHR" => {
            entry(crate::layer::wait::signal_semaphore as *const ())
        }
        b"vkWaitSemaphores" | b"vkWaitSemaphoresKHR" => {
            entry(crate::layer::wait::wait_semaphores as *const ())
        }
        b"vkQueuePresentKHR" => entry(crate::layer::queue::present as *const ()),
        b"vkSetLatencySleepModeNV" => {
            entry(crate::layer::latency::set_latency_sleep_mode as *const ())
        }
        b"vkLatencySleepNV" => entry(crate::layer::latency::latency_sleep as *const ()),
        b"vkSetLatencyMarkerNV" => entry(crate::layer::latency::set_latency_marker as *const ()),
        b"vkGetLatencyTimingsNV" => entry(crate::layer::latency::get_latency_timings as *const ()),
        b"vkQueueNotifyOutOfBandNV" => {
            entry(crate::layer::latency::queue_notify_out_of_band as *const ())
        }
        b"vkWaitForPresentKHR" => entry(crate::layer::latency::wait_for_present as *const ()),
        b"vkWaitForPresent2KHR" => entry(crate::layer::latency::wait_for_present2 as *const ()),
        b"vkAntiLagUpdateAMD" => entry(crate::layer::latency::anti_lag_update as *const ()),
        b"vkCreateExternalComputeQueueNV" => {
            entry(crate::layer::external_compute::create_external_compute_queue as *const ())
        }
        b"vkDestroyExternalComputeQueueNV" => {
            entry(crate::layer::external_compute::destroy_external_compute_queue as *const ())
        }
        b"vkGetExternalComputeQueueDataNV" => {
            entry(crate::layer::external_compute::get_external_compute_queue_data as *const ())
        }
        b"vkCreateDeferredOperationKHR" => {
            entry(crate::layer::deferred::create_deferred_operation as *const ())
        }
        b"vkDestroyDeferredOperationKHR" => {
            entry(crate::layer::deferred::destroy_deferred_operation as *const ())
        }
        b"vkGetDeferredOperationMaxConcurrencyKHR" => {
            entry(crate::layer::deferred::get_deferred_operation_max_concurrency as *const ())
        }
        b"vkGetDeferredOperationResultKHR" => {
            entry(crate::layer::deferred::get_deferred_operation_result as *const ())
        }
        b"vkDeferredOperationJoinKHR" => {
            entry(crate::layer::deferred::deferred_operation_join as *const ())
        }
        b"vkSetDebugUtilsObjectNameEXT" => {
            entry(crate::layer::object::set_debug_utils_object_name as *const ())
        }
        b"vkDebugMarkerSetObjectNameEXT" => {
            entry(crate::layer::object::debug_marker_set_object_name as *const ())
        }
        b"vkCmdSetCheckpointNV" => entry(crate::layer::command::set_checkpoint_nv as *const ()),
        b"vkCmdBindInvocationMaskHUAWEI" => {
            entry(crate::layer::command::bind_invocation_mask_huawei as *const ())
        }
        b"vkCmdDrawClusterHUAWEI" => entry(crate::layer::command::draw_cluster_huawei as *const ()),
        b"vkCmdDrawClusterIndirectHUAWEI" => {
            entry(crate::layer::command::draw_cluster_indirect_huawei as *const ())
        }
        b"vkCmdSubpassShadingHUAWEI" => {
            entry(crate::layer::command::subpass_shading_huawei as *const ())
        }
        b"vkCmdBeginPerTileExecutionQCOM" => {
            entry(crate::layer::command::begin_per_tile_execution_qcom as *const ())
        }
        b"vkCmdEndPerTileExecutionQCOM" => {
            entry(crate::layer::command::end_per_tile_execution_qcom as *const ())
        }
        b"vkCmdDispatchTileQCOM" => entry(crate::layer::command::dispatch_tile_qcom as *const ()),
        b"vkCmdBindTileMemoryQCOM" => {
            entry(crate::layer::command::bind_tile_memory_qcom as *const ())
        }
        b"vkCmdBuildClusterAccelerationStructureIndirectNV" => entry(
            crate::layer::command::build_cluster_acceleration_structure_indirect_nv as *const (),
        ),
        b"vkCmdBuildPartitionedAccelerationStructuresNV" => {
            entry(crate::layer::command::build_partitioned_acceleration_structures_nv as *const ())
        }
        _ => crate::layer::coverage::trap(name.to_bytes()),
    }
}

fn entry(pointer: *const ()) -> vk::PFN_vkVoidFunction {
    Some(unsafe { std::mem::transmute::<*const (), unsafe extern "system" fn()>(pointer) })
}
