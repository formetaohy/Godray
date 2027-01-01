use std::sync::OnceLock;

use ash::vk;

fn same<T>(function: T) -> T {
    function
}

pub fn verify() {
    static VERIFIED: OnceLock<()> = OnceLock::new();
    VERIFIED.get_or_init(|| {
        let _: vk::PFN_vkCreateInstance = same(crate::layer::entry::create_instance);
        let _: vk::PFN_vkDestroyInstance = same(crate::layer::entry::destroy_instance);
        let _: vk::PFN_vkCreateDevice = same(crate::layer::entry::create_device);
        let _: vk::PFN_vkDestroyDevice = same(crate::layer::entry::destroy_device);
        let _: vk::PFN_vkEnumeratePhysicalDevices =
            same(crate::layer::entry::enumerate_physical_devices);
        let _: vk::PFN_vkGetPhysicalDeviceProperties =
            same(crate::layer::entry::get_physical_device_properties);
        let _: vk::PFN_vkGetPhysicalDeviceMemoryProperties =
            same(crate::layer::entry::get_physical_device_memory_properties);
        let _: vk::PFN_vkGetPhysicalDeviceQueueFamilyProperties =
            same(crate::layer::entry::get_physical_device_queue_family_properties);
        let _: vk::PFN_vkGetInstanceProcAddr = same(crate::layer::entry::get_instance_proc_addr);
        let _: vk::PFN_vkGetDeviceProcAddr = same(crate::layer::entry::get_device_proc_addr);

        let _: vk::PFN_vkCreateBuffer = same(crate::layer::object::create_buffer);
        let _: vk::PFN_vkDestroyBuffer = same(crate::layer::object::destroy_buffer);
        let _: vk::PFN_vkCreateImage = same(crate::layer::object::create_image);
        let _: vk::PFN_vkDestroyImage = same(crate::layer::object::destroy_image);
        let _: vk::PFN_vkCreateImageView = same(crate::layer::object::create_image_view);
        let _: vk::PFN_vkDestroyImageView = same(crate::layer::object::destroy_image_view);
        let _: vk::PFN_vkCreateBufferView = same(crate::layer::object::create_buffer_view);
        let _: vk::PFN_vkDestroyBufferView = same(crate::layer::object::destroy_buffer_view);
        let _: vk::PFN_vkCreateSampler = same(crate::layer::object::create_sampler);
        let _: vk::PFN_vkDestroySampler = same(crate::layer::object::destroy_sampler);
        let _: vk::PFN_vkCreateShaderModule = same(crate::layer::object::create_shader_module);
        let _: vk::PFN_vkDestroyShaderModule = same(crate::layer::object::destroy_shader_module);
        let _: vk::PFN_vkCreateShadersEXT = same(crate::layer::object::create_shaders);
        let _: vk::PFN_vkDestroyShaderEXT = same(crate::layer::object::destroy_shader);
        let _: vk::PFN_vkCmdBindShadersEXT = same(crate::layer::command::bind_shaders);
        let _: vk::PFN_vkCreateRenderPass = same(crate::layer::object::create_render_pass);
        let _: vk::PFN_vkCreateRenderPass2 = same(crate::layer::object::create_render_pass2);
        let _: vk::PFN_vkDestroyRenderPass = same(crate::layer::object::destroy_render_pass);
        let _: vk::PFN_vkCreateFramebuffer = same(crate::layer::object::create_framebuffer);
        let _: vk::PFN_vkDestroyFramebuffer = same(crate::layer::object::destroy_framebuffer);
        let _: vk::PFN_vkCreateDescriptorSetLayout =
            same(crate::layer::object::create_descriptor_set_layout);
        let _: vk::PFN_vkDestroyDescriptorSetLayout =
            same(crate::layer::object::destroy_descriptor_set_layout);
        let _: vk::PFN_vkCreatePipelineLayout = same(crate::layer::object::create_pipeline_layout);
        let _: vk::PFN_vkDestroyPipelineLayout =
            same(crate::layer::object::destroy_pipeline_layout);
        let _: vk::PFN_vkCreateGraphicsPipelines =
            same(crate::layer::object::create_graphics_pipelines);
        let _: vk::PFN_vkCreateComputePipelines =
            same(crate::layer::object::create_compute_pipelines);
        let _: vk::PFN_vkDestroyPipeline = same(crate::layer::object::destroy_pipeline);
        let _: vk::PFN_vkAllocateDescriptorSets =
            same(crate::layer::object::allocate_descriptor_sets);
        let _: vk::PFN_vkFreeDescriptorSets = same(crate::layer::object::free_descriptor_sets);
        let _: vk::PFN_vkResetDescriptorPool = same(crate::layer::object::reset_descriptor_pool);
        let _: vk::PFN_vkDestroyDescriptorPool =
            same(crate::layer::object::destroy_descriptor_pool);
        let _: vk::PFN_vkCreateDescriptorUpdateTemplate =
            same(crate::layer::object::create_descriptor_update_template);
        let _: vk::PFN_vkDestroyDescriptorUpdateTemplate =
            same(crate::layer::object::destroy_descriptor_update_template);
        let _: vk::PFN_vkUpdateDescriptorSetWithTemplate =
            same(crate::layer::object::update_descriptor_set_with_template);
        let _: vk::PFN_vkUpdateDescriptorSets = same(crate::layer::object::update_descriptor_sets);
        let _: vk::PFN_vkCreateSwapchainKHR = same(crate::layer::object::create_swapchain);
        let _: vk::PFN_vkDestroySwapchainKHR = same(crate::layer::object::destroy_swapchain);
        let _: vk::PFN_vkGetSwapchainImagesKHR = same(crate::layer::object::get_swapchain_images);
        let _: vk::PFN_vkAcquireNextImageKHR = same(crate::layer::object::acquire_next_image);
        let _: vk::PFN_vkAcquireNextImage2KHR = same(crate::layer::object::acquire_next_image2);
        let _: vk::PFN_vkGetDeviceQueue = same(crate::layer::object::get_device_queue);
        let _: vk::PFN_vkGetDeviceQueue2 = same(crate::layer::object::get_device_queue2);
        let _: vk::PFN_vkAllocateMemory = same(crate::layer::object::allocate_memory);
        let _: vk::PFN_vkFreeMemory = same(crate::layer::object::free_memory);
        let _: vk::PFN_vkBindBufferMemory = same(crate::layer::object::bind_buffer_memory);
        let _: vk::PFN_vkBindImageMemory = same(crate::layer::object::bind_image_memory);
        let _: vk::PFN_vkBindBufferMemory2 = same(crate::layer::object::bind_buffer_memory2);
        let _: vk::PFN_vkBindImageMemory2 = same(crate::layer::object::bind_image_memory2);
        let _: vk::PFN_vkMapMemory = same(crate::layer::object::map_memory);
        let _: vk::PFN_vkMapMemory2KHR = same(crate::layer::object::map_memory2);
        let _: vk::PFN_vkUnmapMemory = same(crate::layer::object::unmap_memory);
        let _: vk::PFN_vkFlushMappedMemoryRanges =
            same(crate::layer::object::flush_mapped_memory_ranges);
        let _: vk::PFN_vkCreateSemaphore = same(crate::layer::object::create_semaphore);
        let _: vk::PFN_vkDestroySemaphore = same(crate::layer::object::destroy_semaphore);
        let _: vk::PFN_vkGetSemaphoreWin32HandleKHR =
            same(crate::layer::external::get_semaphore_win32_handle);
        let _: vk::PFN_vkGetSemaphoreFdKHR = same(crate::layer::external::get_semaphore_fd);
        let _: vk::PFN_vkImportSemaphoreWin32HandleKHR =
            same(crate::layer::external::import_semaphore_win32_handle);
        let _: vk::PFN_vkImportSemaphoreFdKHR = same(crate::layer::external::import_semaphore_fd);
        let _: vk::PFN_vkGetFenceWin32HandleKHR =
            same(crate::layer::external::get_fence_win32_handle);
        let _: vk::PFN_vkGetFenceFdKHR = same(crate::layer::external::get_fence_fd);
        let _: vk::PFN_vkImportFenceWin32HandleKHR =
            same(crate::layer::external::import_fence_win32_handle);
        let _: vk::PFN_vkImportFenceFdKHR = same(crate::layer::external::import_fence_fd);
        let _: vk::PFN_vkCreateEvent = same(crate::layer::object::create_event);
        let _: vk::PFN_vkDestroyEvent = same(crate::layer::object::destroy_event);
        let _: vk::PFN_vkCreateQueryPool = same(crate::layer::object::create_query_pool);
        let _: vk::PFN_vkDestroyQueryPool = same(crate::layer::object::destroy_query_pool);
        let _: vk::PFN_vkGetQueryPoolResults = same(crate::layer::object::get_query_pool_results);
        let _: vk::PFN_vkCreateCommandPool = same(crate::layer::object::create_command_pool);
        let _: vk::PFN_vkDestroyCommandPool = same(crate::layer::object::destroy_command_pool);
        let _: vk::PFN_vkSetDebugUtilsObjectNameEXT =
            same(crate::layer::object::set_debug_utils_object_name);
        let _: vk::PFN_vkDebugMarkerSetObjectNameEXT =
            same(crate::layer::object::debug_marker_set_object_name);

        let _: vk::PFN_vkAllocateCommandBuffers =
            same(crate::layer::command::allocate_command_buffers);
        let _: vk::PFN_vkFreeCommandBuffers = same(crate::layer::command::free_command_buffers);
        let _: vk::PFN_vkResetCommandBuffer = same(crate::layer::command::reset_command_buffer);
        let _: vk::PFN_vkResetCommandPool = same(crate::layer::command::reset_command_pool);
        let _: vk::PFN_vkBeginCommandBuffer = same(crate::layer::command::begin_command_buffer);
        let _: vk::PFN_vkEndCommandBuffer = same(crate::layer::command::end_command_buffer);
        let _: vk::PFN_vkCmdBeginRenderPass = same(crate::layer::command::begin_render_pass);
        let _: vk::PFN_vkCmdBeginRenderPass2 = same(crate::layer::command::begin_render_pass2);
        let _: vk::PFN_vkCmdNextSubpass = same(crate::layer::command::next_subpass);
        let _: vk::PFN_vkCmdNextSubpass2 = same(crate::layer::command::next_subpass2);
        let _: vk::PFN_vkCmdEndRenderPass = same(crate::layer::command::end_render_pass);
        let _: vk::PFN_vkCmdEndRenderPass2 = same(crate::layer::command::end_render_pass2);
        let _: vk::PFN_vkCmdBeginRendering = same(crate::layer::command::begin_rendering);
        let _: vk::PFN_vkCmdEndRendering = same(crate::layer::command::end_rendering);
        let _: vk::PFN_vkCmdBindPipeline = same(crate::layer::command::bind_pipeline);
        let _: vk::PFN_vkCmdBindDescriptorSets = same(crate::layer::command::bind_descriptor_sets);
        let _: vk::PFN_vkCmdBindVertexBuffers = same(crate::layer::command::bind_vertex_buffers);
        let _: vk::PFN_vkCmdBindVertexBuffers2 = same(crate::layer::command::bind_vertex_buffers2);
        let _: vk::PFN_vkCmdBindIndexBuffer = same(crate::layer::command::bind_index_buffer);
        let _: vk::PFN_vkCmdBindIndexBuffer2KHR = same(crate::layer::command::bind_index_buffer2);
        let _: vk::PFN_vkCmdPushConstants = same(crate::layer::command::push_constants);
        let _: vk::PFN_vkCmdSetViewport = same(crate::layer::command::set_viewport);
        let _: vk::PFN_vkCmdSetScissor = same(crate::layer::command::set_scissor);
        let _: vk::PFN_vkCmdSetViewportWithCount =
            same(crate::layer::command::set_viewport_with_count);
        let _: vk::PFN_vkCmdSetScissorWithCount =
            same(crate::layer::command::set_scissor_with_count);
        let _: vk::PFN_vkCmdDraw = same(crate::layer::command::draw);
        let _: vk::PFN_vkCmdDrawIndexed = same(crate::layer::command::draw_indexed);
        let _: vk::PFN_vkCmdDrawIndirect = same(crate::layer::command::draw_indirect);
        let _: vk::PFN_vkCmdDrawIndexedIndirect =
            same(crate::layer::command::draw_indexed_indirect);
        let _: vk::PFN_vkCmdDrawIndirectCount = same(crate::layer::command::draw_indirect_count);
        let _: vk::PFN_vkCmdDrawIndexedIndirectCount =
            same(crate::layer::command::draw_indexed_indirect_count);
        let _: vk::PFN_vkCmdDispatch = same(crate::layer::command::dispatch);
        let _: vk::PFN_vkCmdDispatchIndirect = same(crate::layer::command::dispatch_indirect);
        let _: vk::PFN_vkCmdDispatchBase = same(crate::layer::command::dispatch_base);
        let _: vk::PFN_vkCmdCopyBuffer = same(crate::layer::command::copy_buffer);
        let _: vk::PFN_vkCmdCopyBuffer2 = same(crate::layer::command::copy_buffer2);
        let _: vk::PFN_vkCmdCopyImage = same(crate::layer::command::copy_image);
        let _: vk::PFN_vkCmdCopyImage2 = same(crate::layer::command::copy_image2);
        let _: vk::PFN_vkCmdBlitImage = same(crate::layer::command::blit_image);
        let _: vk::PFN_vkCmdBlitImage2 = same(crate::layer::command::blit_image2);
        let _: vk::PFN_vkCmdResolveImage = same(crate::layer::command::resolve_image);
        let _: vk::PFN_vkCmdResolveImage2 = same(crate::layer::command::resolve_image2);
        let _: vk::PFN_vkCmdClearAttachments = same(crate::layer::command::clear_attachments);
        let _: vk::PFN_vkCmdClearColorImage = same(crate::layer::command::clear_color_image);
        let _: vk::PFN_vkCmdClearDepthStencilImage =
            same(crate::layer::command::clear_depth_stencil_image);
        let _: vk::PFN_vkCmdFillBuffer = same(crate::layer::command::fill_buffer);
        let _: vk::PFN_vkCmdUpdateBuffer = same(crate::layer::command::update_buffer);
        let _: vk::PFN_vkCmdCopyBufferToImage = same(crate::layer::command::copy_buffer_to_image);
        let _: vk::PFN_vkCmdCopyBufferToImage2 = same(crate::layer::command::copy_buffer_to_image2);
        let _: vk::PFN_vkCmdCopyImageToBuffer = same(crate::layer::command::copy_image_to_buffer);
        let _: vk::PFN_vkCmdCopyImageToBuffer2 = same(crate::layer::command::copy_image_to_buffer2);
        let _: vk::PFN_vkCmdPipelineBarrier = same(crate::layer::command::pipeline_barrier);
        let _: vk::PFN_vkCmdPipelineBarrier2 = same(crate::layer::command::pipeline_barrier2);
        let _: vk::PFN_vkCmdBeginDebugUtilsLabelEXT =
            same(crate::layer::command::begin_debug_utils_label);
        let _: vk::PFN_vkCmdEndDebugUtilsLabelEXT =
            same(crate::layer::command::end_debug_utils_label);
        let _: vk::PFN_vkCmdInsertDebugUtilsLabelEXT =
            same(crate::layer::command::insert_debug_utils_label);
        let _: vk::PFN_vkCmdDebugMarkerBeginEXT = same(crate::layer::command::debug_marker_begin);
        let _: vk::PFN_vkCmdDebugMarkerEndEXT = same(crate::layer::command::debug_marker_end);
        let _: vk::PFN_vkCmdDebugMarkerInsertEXT = same(crate::layer::command::debug_marker_insert);
        let _: vk::PFN_vkCmdExecuteCommands = same(crate::layer::command::execute_commands);
        let _: vk::PFN_vkCmdSetCullMode = same(crate::layer::command::set_cull_mode);
        let _: vk::PFN_vkCmdSetFrontFace = same(crate::layer::command::set_front_face);
        let _: vk::PFN_vkCmdSetPrimitiveTopology =
            same(crate::layer::command::set_primitive_topology);
        let _: vk::PFN_vkCmdSetPrimitiveRestartEnable =
            same(crate::layer::command::set_primitive_restart_enable);
        let _: vk::PFN_vkCmdSetDepthTestEnable = same(crate::layer::command::set_depth_test_enable);
        let _: vk::PFN_vkCmdSetDepthWriteEnable =
            same(crate::layer::command::set_depth_write_enable);
        let _: vk::PFN_vkCmdSetDepthCompareOp = same(crate::layer::command::set_depth_compare_op);
        let _: vk::PFN_vkCmdSetDepthBoundsTestEnable =
            same(crate::layer::command::set_depth_bounds_test_enable);
        let _: vk::PFN_vkCmdSetDepthBounds = same(crate::layer::command::set_depth_bounds);
        let _: vk::PFN_vkCmdSetDepthBias = same(crate::layer::command::set_depth_bias);
        let _: vk::PFN_vkCmdSetDepthBiasEnable = same(crate::layer::command::set_depth_bias_enable);
        let _: vk::PFN_vkCmdSetStencilTestEnable =
            same(crate::layer::command::set_stencil_test_enable);
        let _: vk::PFN_vkCmdSetStencilOp = same(crate::layer::command::set_stencil_op);
        let _: vk::PFN_vkCmdSetStencilCompareMask =
            same(crate::layer::command::set_stencil_compare_mask);
        let _: vk::PFN_vkCmdSetStencilWriteMask =
            same(crate::layer::command::set_stencil_write_mask);
        let _: vk::PFN_vkCmdSetStencilReference =
            same(crate::layer::command::set_stencil_reference);
        let _: vk::PFN_vkCmdSetRasterizerDiscardEnable =
            same(crate::layer::command::set_rasterizer_discard_enable);
        let _: vk::PFN_vkCmdSetBlendConstants = same(crate::layer::command::set_blend_constants);
        let _: vk::PFN_vkCmdSetLogicOpEXT = same(crate::layer::command::set_logic_op);
        let _: vk::PFN_vkCmdSetLineWidth = same(crate::layer::command::set_line_width);
        let _: vk::PFN_vkCmdSetColorWriteEnableEXT =
            same(crate::layer::command::set_color_write_enable);
        let _: vk::PFN_vkCmdDrawMeshTasksEXT = same(crate::layer::command::draw_mesh_tasks);
        let _: vk::PFN_vkCmdDrawMeshTasksIndirectEXT =
            same(crate::layer::command::draw_mesh_tasks_indirect);
        let _: vk::PFN_vkCmdDrawMeshTasksIndirectCountEXT =
            same(crate::layer::command::draw_mesh_tasks_indirect_count);
        let _: vk::PFN_vkCmdPushDescriptorSetKHR = same(crate::layer::command::push_descriptor_set);
        let _: vk::PFN_vkCmdPushDescriptorSetWithTemplateKHR =
            same(crate::layer::command::push_descriptor_set_with_template);
        let _: vk::PFN_vkCmdBindDescriptorSets2KHR =
            same(crate::layer::command::bind_descriptor_sets2);
        let _: vk::PFN_vkCmdTraceRaysKHR = same(crate::layer::command::trace_rays);
        let _: vk::PFN_vkCmdTraceRaysNV = same(crate::layer::command::trace_rays_nv);
        let _: vk::PFN_vkCmdTraceRaysIndirectKHR = same(crate::layer::command::trace_rays_indirect);
        let _: vk::PFN_vkCmdTraceRaysIndirect2KHR =
            same(crate::layer::command::trace_rays_indirect2);
        let _: vk::PFN_vkCmdBuildAccelerationStructuresKHR =
            same(crate::layer::command::build_acceleration_structures);
        let _: vk::PFN_vkCmdBuildAccelerationStructuresIndirectKHR =
            same(crate::layer::command::build_acceleration_structures_indirect);
        let _: vk::PFN_vkCmdCopyAccelerationStructureKHR =
            same(crate::layer::command::copy_acceleration_structure);
        let _: vk::PFN_vkCmdCopyAccelerationStructureToMemoryKHR =
            same(crate::layer::command::copy_acceleration_structure_to_memory);
        let _: vk::PFN_vkCmdCopyMemoryToAccelerationStructureKHR =
            same(crate::layer::command::copy_memory_to_acceleration_structure);
        let _: vk::PFN_vkCreateAccelerationStructureKHR =
            same(crate::layer::object::create_acceleration_structure);
        let _: vk::PFN_vkDestroyAccelerationStructureKHR =
            same(crate::layer::object::destroy_acceleration_structure);
        let _: vk::PFN_vkGetAccelerationStructureDeviceAddressKHR =
            same(crate::layer::object::get_acceleration_structure_device_address);
        let _: vk::PFN_vkCreateAccelerationStructureNV =
            same(crate::layer::object::create_acceleration_structure_nv);
        let _: vk::PFN_vkDestroyAccelerationStructureNV =
            same(crate::layer::object::destroy_acceleration_structure_nv);
        let _: vk::PFN_vkGetAccelerationStructureMemoryRequirementsNV =
            same(crate::layer::object::get_acceleration_structure_memory_requirements_nv);
        let _: vk::PFN_vkBindAccelerationStructureMemoryNV =
            same(crate::layer::object::bind_acceleration_structure_memory_nv);
        let _: vk::PFN_vkGetAccelerationStructureHandleNV =
            same(crate::layer::object::get_acceleration_structure_handle_nv);
        let _: vk::PFN_vkCreateRayTracingPipelinesKHR =
            same(crate::layer::object::create_ray_tracing_pipelines);
        let _: vk::PFN_vkGetRayTracingShaderGroupHandlesKHR =
            same(crate::layer::object::get_ray_tracing_shader_group_handles);
        let _: crate::layer::ffi::FnGetRayTracingShaderGroupHandles =
            same(crate::layer::object::get_ray_tracing_shader_group_handles_nv);
        let _: vk::PFN_vkCreateRayTracingPipelinesNV =
            same(crate::layer::object::create_ray_tracing_pipelines_nv);
        let _: vk::PFN_vkCompileDeferredNV = same(crate::layer::object::compile_deferred_nv);
        let _: vk::PFN_vkCreateDeferredOperationKHR =
            same(crate::layer::deferred::create_deferred_operation);
        let _: vk::PFN_vkDestroyDeferredOperationKHR =
            same(crate::layer::deferred::destroy_deferred_operation);
        let _: vk::PFN_vkGetDeferredOperationMaxConcurrencyKHR =
            same(crate::layer::deferred::get_deferred_operation_max_concurrency);
        let _: vk::PFN_vkGetDeferredOperationResultKHR =
            same(crate::layer::deferred::get_deferred_operation_result);
        let _: vk::PFN_vkDeferredOperationJoinKHR =
            same(crate::layer::deferred::deferred_operation_join);
        let _: vk::PFN_vkGetRayTracingCaptureReplayShaderGroupHandlesKHR =
            same(crate::layer::object::get_ray_tracing_capture_replay_shader_group_handles);
        let _: vk::PFN_vkGetImageViewHandleNVX =
            same(crate::layer::object::get_image_view_handle_nvx);
        let _: vk::PFN_vkGetImageViewAddressNVX =
            same(crate::layer::object::get_image_view_address_nvx);
        let _: vk::PFN_vkBuildAccelerationStructuresKHR =
            same(crate::layer::object::build_acceleration_structures);
        let _: vk::PFN_vkCopyAccelerationStructureKHR =
            same(crate::layer::object::copy_acceleration_structure);
        let _: vk::PFN_vkCopyAccelerationStructureToMemoryKHR =
            same(crate::layer::object::copy_acceleration_structure_to_memory);
        let _: vk::PFN_vkCopyMemoryToAccelerationStructureKHR =
            same(crate::layer::object::copy_memory_to_acceleration_structure);
        let _: vk::PFN_vkCmdResetQueryPool = same(crate::layer::command::reset_query_pool);
        let _: vk::PFN_vkCmdBeginQuery = same(crate::layer::command::begin_query);
        let _: vk::PFN_vkCmdBeginQueryIndexedEXT = same(crate::layer::command::begin_query_indexed);
        let _: vk::PFN_vkCmdEndQuery = same(crate::layer::command::end_query);
        let _: vk::PFN_vkCmdEndQueryIndexedEXT = same(crate::layer::command::end_query_indexed);
        let _: vk::PFN_vkCmdPushDescriptorSet2KHR =
            same(crate::layer::command::push_descriptor_set2);
        let _: vk::PFN_vkCmdPushDescriptorSetWithTemplate2KHR =
            same(crate::layer::command::push_descriptor_set_with_template2);
        let _: vk::PFN_vkCmdPushConstants2KHR = same(crate::layer::command::push_constants2);
        let _: vk::PFN_vkCmdWriteTimestamp = same(crate::layer::command::write_timestamp);
        let _: vk::PFN_vkCmdWriteTimestamp2 = same(crate::layer::command::write_timestamp2);
        let _: vk::PFN_vkCmdCopyQueryPoolResults =
            same(crate::layer::command::copy_query_pool_results);
        let _: vk::PFN_vkCmdSetEvent = same(crate::layer::command::set_event);
        let _: vk::PFN_vkCmdSetEvent2 = same(crate::layer::command::set_event2);
        let _: vk::PFN_vkCmdResetEvent = same(crate::layer::command::reset_event);
        let _: vk::PFN_vkCmdResetEvent2 = same(crate::layer::command::reset_event2);
        let _: vk::PFN_vkCmdWaitEvents = same(crate::layer::command::wait_events);
        let _: vk::PFN_vkCmdWaitEvents2 = same(crate::layer::command::wait_events2);
        let _: vk::PFN_vkCmdSetDepthBias2EXT = same(crate::layer::command::set_depth_bias2);
        let _: vk::PFN_vkCmdSetAlphaToCoverageEnableEXT =
            same(crate::layer::command::set_alpha_to_coverage_enable);
        let _: vk::PFN_vkCmdSetColorBlendEnableEXT =
            same(crate::layer::command::set_color_blend_enable);
        let _: vk::PFN_vkCmdSetColorBlendEquationEXT =
            same(crate::layer::command::set_color_blend_equation);
        let _: vk::PFN_vkCmdSetLogicOpEnableEXT = same(crate::layer::command::set_logic_op_enable);
        let _: vk::PFN_vkCmdSetPatchControlPointsEXT =
            same(crate::layer::command::set_patch_control_points);
        let _: vk::PFN_vkCmdSetTessellationDomainOriginEXT =
            same(crate::layer::command::set_tessellation_domain_origin);
        let _: vk::PFN_vkCmdSetDepthClipEnableEXT =
            same(crate::layer::command::set_depth_clip_enable);
        let _: vk::PFN_vkCmdSetDepthClipNegativeOneToOneEXT =
            same(crate::layer::command::set_depth_clip_negative_one_to_one);
        let _: vk::PFN_vkCmdSetLineStippleKHR = same(crate::layer::command::set_line_stipple);
        let _: vk::PFN_vkCmdDrawMultiEXT = same(crate::layer::command::draw_multi);
        let _: vk::PFN_vkCmdDrawMultiIndexedEXT = same(crate::layer::command::draw_multi_indexed);
        let _: vk::PFN_vkCmdWriteBufferMarkerAMD = same(crate::layer::command::write_buffer_marker);
        let _: vk::PFN_vkCmdWriteBufferMarker2AMD =
            same(crate::layer::command::write_buffer_marker2);
        let _: vk::PFN_vkCmdSetPolygonModeEXT = same(crate::layer::command::set_polygon_mode);
        let _: vk::PFN_vkCmdSetRasterizationSamplesEXT =
            same(crate::layer::command::set_rasterization_samples);
        let _: vk::PFN_vkCmdSetSampleMaskEXT = same(crate::layer::command::set_sample_mask);
        let _: vk::PFN_vkCmdSetColorWriteMaskEXT =
            same(crate::layer::command::set_color_write_mask);
        let _: vk::PFN_vkCmdSetAlphaToOneEnableEXT =
            same(crate::layer::command::set_alpha_to_one_enable);
        let _: vk::PFN_vkCmdSetVertexInputEXT = same(crate::layer::command::set_vertex_input);
        let _: vk::PFN_vkCmdSetProvokingVertexModeEXT =
            same(crate::layer::command::set_provoking_vertex_mode);
        let _: vk::PFN_vkCmdSetLineRasterizationModeEXT =
            same(crate::layer::command::set_line_rasterization_mode);
        let _: vk::PFN_vkCmdSetLineStippleEnableEXT =
            same(crate::layer::command::set_line_stipple_enable);
        let _: vk::PFN_vkCmdSetSampleLocationsEXT =
            same(crate::layer::command::set_sample_locations);
        let _: vk::PFN_vkCmdSetRenderingAttachmentLocationsKHR =
            same(crate::layer::command::set_rendering_attachment_locations);
        let _: vk::PFN_vkCmdSetRenderingInputAttachmentIndicesKHR =
            same(crate::layer::command::set_rendering_input_attachment_indices);
        let _: vk::PFN_vkCmdSetDepthClampEnableEXT =
            same(crate::layer::command::set_depth_clamp_enable);
        let _: vk::PFN_vkCmdSetRasterizationStreamEXT =
            same(crate::layer::command::set_rasterization_stream);
        let _: vk::PFN_vkCmdSetConservativeRasterizationModeEXT =
            same(crate::layer::command::set_conservative_rasterization_mode);
        let _: vk::PFN_vkCmdSetExtraPrimitiveOverestimationSizeEXT =
            same(crate::layer::command::set_extra_primitive_overestimation_size);
        let _: vk::PFN_vkCmdSetSampleLocationsEnableEXT =
            same(crate::layer::command::set_sample_locations_enable);
        let _: vk::PFN_vkCmdSetColorBlendAdvancedEXT =
            same(crate::layer::command::set_color_blend_advanced);
        let _: vk::PFN_vkCmdBeginConditionalRenderingEXT =
            same(crate::layer::command::begin_conditional_rendering);
        let _: vk::PFN_vkCmdEndConditionalRenderingEXT =
            same(crate::layer::command::end_conditional_rendering);
        let _: vk::PFN_vkCmdSetDiscardRectangleEXT =
            same(crate::layer::command::set_discard_rectangle);
        let _: vk::PFN_vkCmdSetDiscardRectangleEnableEXT =
            same(crate::layer::command::set_discard_rectangle_enable);
        let _: vk::PFN_vkCmdSetDiscardRectangleModeEXT =
            same(crate::layer::command::set_discard_rectangle_mode);
        let _: vk::PFN_vkCmdSetExclusiveScissorNV =
            same(crate::layer::command::set_exclusive_scissor);
        let _: vk::PFN_vkCmdSetExclusiveScissorEnableNV =
            same(crate::layer::command::set_exclusive_scissor_enable);
        let _: vk::PFN_vkCmdSetViewportWScalingNV =
            same(crate::layer::command::set_viewport_w_scaling);
        let _: vk::PFN_vkCmdSetViewportWScalingEnableNV =
            same(crate::layer::command::set_viewport_w_scaling_enable);
        let _: vk::PFN_vkCmdSetCoarseSampleOrderNV =
            same(crate::layer::command::set_coarse_sample_order);
        let _: vk::PFN_vkCmdSetCoverageModulationTableNV =
            same(crate::layer::command::set_coverage_modulation_table);
        let _: vk::PFN_vkCmdSetCoverageModulationModeNV =
            same(crate::layer::command::set_coverage_modulation_mode);
        let _: vk::PFN_vkCmdSetCoverageModulationTableEnableNV =
            same(crate::layer::command::set_coverage_modulation_table_enable);
        let _: vk::PFN_vkCmdSetCoverageReductionModeNV =
            same(crate::layer::command::set_coverage_reduction_mode);
        let _: vk::PFN_vkCmdSetRayTracingPipelineStackSizeKHR =
            same(crate::layer::command::set_ray_tracing_pipeline_stack_size);
        let _: vk::PFN_vkCmdWriteAccelerationStructuresPropertiesKHR =
            same(crate::layer::command::write_acceleration_structures_properties);

        let _: vk::PFN_vkQueueSubmit = same(crate::layer::queue::submit);
        let _: vk::PFN_vkQueueSubmit2 = same(crate::layer::queue::submit2);
        let _: vk::PFN_vkQueuePresentKHR = same(crate::layer::queue::present);

        let _: crate::layer::ffi::FnCreateGpaSessionAmd =
            same(crate::layer::gpa::create_gpa_session);
        let _: crate::layer::ffi::FnDestroyGpaSessionAmd =
            same(crate::layer::gpa::destroy_gpa_session);
        let _: crate::layer::ffi::FnSetGpaDeviceClockModeAmd =
            same(crate::layer::gpa::set_gpa_device_clock_mode);
        let _: crate::layer::ffi::FnGetGpaDeviceClockInfoAmd =
            same(crate::layer::gpa::get_gpa_device_clock_info);
        let _: crate::layer::ffi::FnGetGpaSessionStatusAmd =
            same(crate::layer::gpa::get_gpa_session_status);
        let _: crate::layer::ffi::FnGetGpaSessionResultsAmd =
            same(crate::layer::gpa::get_gpa_session_results);
        let _: crate::layer::ffi::FnResetGpaSessionAmd = same(crate::layer::gpa::reset_gpa_session);
        let _: crate::layer::ffi::FnCmdBeginGpaSessionAmd =
            same(crate::layer::gpa::cmd_begin_gpa_session);
        let _: crate::layer::ffi::FnCmdEndGpaSessionAmd =
            same(crate::layer::gpa::cmd_end_gpa_session);
        let _: crate::layer::ffi::FnCmdBeginGpaSampleAmd =
            same(crate::layer::gpa::cmd_begin_gpa_sample);
        let _: crate::layer::ffi::FnCmdEndGpaSampleAmd =
            same(crate::layer::gpa::cmd_end_gpa_sample);
        let _: crate::layer::ffi::FnCmdCopyGpaSessionResultsAmd =
            same(crate::layer::gpa::cmd_copy_gpa_session_results);
    });
}
