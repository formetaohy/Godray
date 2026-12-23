use crate::shader;
use crate::support::{pump_messages, running};
use crate::vk_support::{
    Win32Context, create_address_buffer, create_device, create_standard_swapchain,
    has_extension_property, win32_context,
};
use ash::vk;
use ash::vk::Handle;
use std::ffi::{CStr, c_void};

const EXECUTION_GRAPH_BIND_POINT: i32 = 1_000_134_000;
const EXECUTION_GRAPH_SCRATCH_USAGE: u32 = 0x0200_0000;
const STRUCTURE_TYPE_EXECUTION_GRAPH_PIPELINE_CREATE_INFO_AMDX: i32 = 1_000_134_003;
const STRUCTURE_TYPE_EXECUTION_GRAPH_PIPELINE_SCRATCH_SIZE_AMDX: i32 = 1_000_134_002;
const STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_NODE_CREATE_INFO_AMDX: i32 = 1_000_134_004;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_ENQUEUE_FEATURES_AMDX: i32 = 1_000_134_000;
const OUTPUT_BYTES: u64 = 256;

#[repr(C)]
struct ShaderEnqueueFeatures {
    s_type: i32,
    p_next: *mut c_void,
    shader_enqueue: u32,
    shader_mesh_enqueue: u32,
}

#[repr(C)]
struct PipelineShaderStageNodeCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    p_name: *const std::ffi::c_char,
    index: u32,
}

#[repr(C)]
struct ExecutionGraphPipelineCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    flags: u32,
    stage_count: u32,
    p_stages: *const vk::PipelineShaderStageCreateInfo<'static>,
    p_library_info: *const c_void,
    layout: u64,
    base_pipeline_handle: u64,
    base_pipeline_index: i32,
}

#[repr(C)]
struct ExecutionGraphPipelineScratchSize {
    s_type: i32,
    p_next: *mut c_void,
    min_size: u64,
    max_size: u64,
    size_granularity: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DispatchGraphInfo {
    node_index: u32,
    payload_count: u32,
    payloads: u64,
    payload_stride: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DispatchGraphCountInfo {
    count: u32,
    infos: u64,
    stride: u64,
}

type FnCreateExecutionGraphPipelines = unsafe extern "system" fn(
    vk::Device,
    vk::PipelineCache,
    u32,
    *const ExecutionGraphPipelineCreateInfo,
    *const c_void,
    *mut vk::Pipeline,
) -> vk::Result;
type FnGetExecutionGraphPipelineScratchSize = unsafe extern "system" fn(
    vk::Device,
    vk::Pipeline,
    *mut ExecutionGraphPipelineScratchSize,
) -> vk::Result;
type FnGetExecutionGraphPipelineNodeIndex = unsafe extern "system" fn(
    vk::Device,
    vk::Pipeline,
    *const PipelineShaderStageNodeCreateInfo,
    *mut u32,
) -> vk::Result;
type FnCmdInitializeGraphScratchMemory =
    unsafe extern "system" fn(vk::CommandBuffer, vk::Pipeline, vk::DeviceAddress, vk::DeviceSize);
type FnCmdDispatchGraph = unsafe extern "system" fn(
    vk::CommandBuffer,
    vk::DeviceAddress,
    vk::DeviceSize,
    *const DispatchGraphCountInfo,
);

fn load_function<F: Copy>(
    instance: &ash::Instance,
    device: vk::Device,
    name: &CStr,
) -> Result<F, String> {
    let pointer =
        unsafe { instance.get_device_proc_addr(device, name.as_ptr()) }.ok_or_else(|| {
            format!(
                "execution graph unsupported: missing {}",
                name.to_string_lossy()
            )
        })?;
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<(vk::PhysicalDevice, u32), String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        for (index, family) in families.iter().enumerate() {
            let present = unsafe {
                surface_instance.get_physical_device_surface_support(
                    physical,
                    index as u32,
                    surface,
                )
            }
            .unwrap_or(false);
            if family.queue_count > 0
                && family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                && present
            {
                return Ok((physical, index as u32));
            }
        }
    }
    Err("execution graph unsupported: no graphics presenting Vulkan device".to_owned())
}

fn create_shader_module(device: &ash::Device, code: &[u8]) -> Result<vk::ShaderModule, String> {
    if !code.len().is_multiple_of(4) || code.is_empty() {
        return Err("execution graph shader is not aligned SPIR-V".to_owned());
    }
    let words: Vec<u32> = code
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect();
    unsafe {
        device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None)
    }
    .map_err(|error| format!("execution graph shader module: {error}"))
}

fn run() -> Result<(), String> {
    let unbound = std::env::var("GODRAY_PROBE_MODE").is_ok_and(|mode| mode == "unbound");
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(c"godray-vk-execution-graph-probe", vk::API_VERSION_1_3)?;
    let (physical, queue_family) = find_physical(&instance, &surface_instance, surface)?;
    let properties = unsafe { instance.enumerate_device_extension_properties(physical) }
        .map_err(|error| format!("device extensions: {error}"))?;
    for extension in [
        c"VK_AMDX_shader_enqueue",
        c"VK_KHR_pipeline_library",
        c"VK_KHR_maintenance5",
        c"VK_KHR_swapchain",
    ] {
        if !has_extension_property(&properties, extension) {
            return Err(format!(
                "execution graph unsupported: missing {}",
                extension.to_string_lossy()
            ));
        }
    }
    let mut enqueue = ShaderEnqueueFeatures {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_ENQUEUE_FEATURES_AMDX,
        p_next: std::ptr::null_mut(),
        shader_enqueue: 0,
        shader_mesh_enqueue: 0,
    };
    let mut vulkan12 = vk::PhysicalDeviceVulkan12Features {
        p_next: (&raw mut enqueue).cast(),
        ..Default::default()
    };
    let mut features = vk::PhysicalDeviceFeatures2 {
        p_next: (&raw mut vulkan12).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(physical, &mut features) };
    if enqueue.shader_enqueue == 0 {
        return Err(
            "execution graph unsupported: missing VK_AMDX_shader_enqueue shaderEnqueue feature"
                .to_owned(),
        );
    }
    if vulkan12.buffer_device_address == 0 {
        return Err("execution graph unsupported: missing bufferDeviceAddress feature".to_owned());
    }
    enqueue.shader_enqueue = 1;
    enqueue.shader_mesh_enqueue = 0;
    enqueue.p_next = std::ptr::null_mut();
    let vulkan12 = vk::PhysicalDeviceVulkan12Features {
        p_next: (&raw mut enqueue).cast(),
        buffer_device_address: vk::TRUE,
        ..Default::default()
    };
    let extensions = [
        c"VK_KHR_swapchain".as_ptr(),
        c"VK_AMDX_shader_enqueue".as_ptr(),
        c"VK_KHR_pipeline_library".as_ptr(),
        c"VK_KHR_maintenance5".as_ptr(),
    ];
    let mut create_info = vk::DeviceCreateInfo::default().enabled_extension_names(&extensions);
    create_info.p_next = (&raw const vulkan12).cast();
    let (device, queue) = create_device(&instance, physical, queue_family, create_info)?;
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let swapchain = create_standard_swapchain(
        &device,
        &swapchain_device,
        &surface_instance,
        physical,
        surface,
    )?;

    let bindings = [vk::DescriptorSetLayoutBinding::default()
        .binding(0)
        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
        .descriptor_count(1)
        .stage_flags(vk::ShaderStageFlags::COMPUTE)];
    let set_layout = unsafe {
        device.create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
            None,
        )
    }
    .map_err(|error| format!("execution graph descriptor set layout: {error}"))?;
    let pipeline_layout = unsafe {
        device.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo::default().set_layouts(std::slice::from_ref(&set_layout)),
            None,
        )
    }
    .map_err(|error| format!("execution graph pipeline layout: {error}"))?;
    let shader_code = shader::bytecode("vk_execution_graph")?;
    let module = create_shader_module(&device, &shader_code)?;

    let create_pipelines: FnCreateExecutionGraphPipelines = load_function(
        &instance,
        device.handle(),
        c"vkCreateExecutionGraphPipelinesAMDX",
    )?;
    let query_scratch: FnGetExecutionGraphPipelineScratchSize = load_function(
        &instance,
        device.handle(),
        c"vkGetExecutionGraphPipelineScratchSizeAMDX",
    )?;
    let query_node: FnGetExecutionGraphPipelineNodeIndex = load_function(
        &instance,
        device.handle(),
        c"vkGetExecutionGraphPipelineNodeIndexAMDX",
    )?;
    let initialize_scratch: FnCmdInitializeGraphScratchMemory = load_function(
        &instance,
        device.handle(),
        c"vkCmdInitializeGraphScratchMemoryAMDX",
    )?;
    let dispatch_graph: FnCmdDispatchGraph =
        load_function(&instance, device.handle(), c"vkCmdDispatchGraphAMDX")?;

    let node_name = c"EntryNode";
    let node_info = PipelineShaderStageNodeCreateInfo {
        s_type: STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_NODE_CREATE_INFO_AMDX,
        p_next: std::ptr::null(),
        p_name: node_name.as_ptr(),
        index: 0,
    };
    let mut stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(module)
        .name(node_name);
    stage.p_next = (&raw const node_info).cast();
    let pipeline_create = ExecutionGraphPipelineCreateInfo {
        s_type: STRUCTURE_TYPE_EXECUTION_GRAPH_PIPELINE_CREATE_INFO_AMDX,
        p_next: std::ptr::null(),
        flags: 0,
        stage_count: 1,
        p_stages: (&raw const stage).cast(),
        p_library_info: std::ptr::null(),
        layout: pipeline_layout.as_raw(),
        base_pipeline_handle: 0,
        base_pipeline_index: -1,
    };
    let mut pipeline = vk::Pipeline::null();
    let result = unsafe {
        create_pipelines(
            device.handle(),
            vk::PipelineCache::null(),
            1,
            &pipeline_create,
            std::ptr::null(),
            &mut pipeline,
        )
    };
    if result != vk::Result::SUCCESS {
        return Err(format!(
            "execution graph pipeline creation failed: {result:?}"
        ));
    }
    let mut scratch = ExecutionGraphPipelineScratchSize {
        s_type: STRUCTURE_TYPE_EXECUTION_GRAPH_PIPELINE_SCRATCH_SIZE_AMDX,
        p_next: std::ptr::null_mut(),
        min_size: 0,
        max_size: 0,
        size_granularity: 0,
    };
    let result = unsafe { query_scratch(device.handle(), pipeline, &mut scratch) };
    if result != vk::Result::SUCCESS {
        return Err(format!("execution graph scratch query failed: {result:?}"));
    }
    let scratch_size = if scratch.min_size == 0 {
        scratch.size_granularity.max(1)
    } else {
        scratch.min_size
    };
    let node_query = PipelineShaderStageNodeCreateInfo {
        s_type: STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_NODE_CREATE_INFO_AMDX,
        p_next: std::ptr::null(),
        p_name: node_name.as_ptr(),
        index: 0,
    };
    let mut node_index = 0u32;
    let result = unsafe { query_node(device.handle(), pipeline, &node_query, &mut node_index) };
    if result != vk::Result::SUCCESS {
        return Err(format!("execution graph node query failed: {result:?}"));
    }

    let (output, output_memory, _) = create_address_buffer(
        &instance,
        physical,
        &device,
        OUTPUT_BYTES,
        vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let (scratch_buffer, scratch_memory, scratch_address) = create_address_buffer(
        &instance,
        physical,
        &device,
        scratch_size,
        vk::BufferUsageFlags::from_raw(EXECUTION_GRAPH_SCRATCH_USAGE),
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let pool_sizes = [vk::DescriptorPoolSize {
        ty: vk::DescriptorType::STORAGE_BUFFER,
        descriptor_count: 1,
    }];
    let descriptor_pool = unsafe {
        device.create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo::default()
                .pool_sizes(&pool_sizes)
                .max_sets(1),
            None,
        )
    }
    .map_err(|error| format!("execution graph descriptor pool: {error}"))?;
    let descriptor_set = unsafe {
        device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(descriptor_pool)
                .set_layouts(std::slice::from_ref(&set_layout)),
        )
    }
    .map_err(|error| format!("execution graph descriptor set: {error}"))?[0];
    let buffer_info = vk::DescriptorBufferInfo::default()
        .buffer(output)
        .offset(0)
        .range(OUTPUT_BYTES);
    let writes = [vk::WriteDescriptorSet::default()
        .dst_set(descriptor_set)
        .dst_binding(0)
        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
        .buffer_info(std::slice::from_ref(&buffer_info))];
    unsafe { device.update_descriptor_sets(&writes, &[]) };

    let command_pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(queue_family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
            None,
        )
    }
    .map_err(|error| format!("execution graph command pool: {error}"))?;
    let command = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("execution graph command buffer: {error}"))?[0];
    let acquire = unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
        .map_err(|error| format!("execution graph acquire semaphore: {error}"))?;
    let rendered = unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
        .map_err(|error| format!("execution graph render semaphore: {error}"))?;
    let bind_point = vk::PipelineBindPoint::from_raw(EXECUTION_GRAPH_BIND_POINT);
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
        pump_messages();
        let (image_index, _) = unsafe {
            swapchain_device.acquire_next_image(
                swapchain.handle,
                u64::MAX,
                acquire,
                vk::Fence::null(),
            )
        }
        .map_err(|error| format!("execution graph acquire: {error}"))?;
        unsafe {
            device
                .reset_command_pool(command_pool, vk::CommandPoolResetFlags::empty())
                .map_err(|error| format!("execution graph reset command pool: {error}"))?;
            device
                .begin_command_buffer(
                    command,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("execution graph begin command buffer: {error}"))?;
            let clear = vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.1, 0.2, 0.3, 1.0],
                },
            };
            let begin = vk::RenderPassBeginInfo::default()
                .render_pass(swapchain.render_pass)
                .framebuffer(swapchain.framebuffers[image_index as usize])
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: swapchain.extent,
                })
                .clear_values(std::slice::from_ref(&clear));
            device.cmd_begin_render_pass(command, &begin, vk::SubpassContents::INLINE);
            device.cmd_end_render_pass(command);
            device.cmd_fill_buffer(command, output, 0, OUTPUT_BYTES, 0);
            let to_compute = vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(output)
                .offset(0)
                .size(vk::WHOLE_SIZE);
            device.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                std::slice::from_ref(&to_compute),
                &[],
            );
            device.cmd_bind_pipeline(command, bind_point, pipeline);
            if !unbound {
                device.cmd_bind_descriptor_sets(
                    command,
                    bind_point,
                    pipeline_layout,
                    0,
                    std::slice::from_ref(&descriptor_set),
                    &[],
                );
            }
            initialize_scratch(command, pipeline, scratch_address, scratch_size);
            let scratch_barrier = vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(scratch_buffer)
                .offset(0)
                .size(vk::WHOLE_SIZE);
            device.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                std::slice::from_ref(&scratch_barrier),
                &[],
            );
            let value = if unbound {
                0xffff_ffff
            } else {
                3 + (frames % 4)
            };
            let payloads = [value];
            let info = DispatchGraphInfo {
                node_index,
                payload_count: 1,
                payloads: payloads.as_ptr() as usize as u64,
                payload_stride: std::mem::size_of::<u32>() as u64,
            };
            let count_info = DispatchGraphCountInfo {
                count: 1,
                infos: (&raw const info) as usize as u64,
                stride: std::mem::size_of::<DispatchGraphInfo>() as u64,
            };
            dispatch_graph(command, scratch_address, scratch_size, &count_info);
            let to_transfer = vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(output)
                .offset(0)
                .size(vk::WHOLE_SIZE);
            let scratch_to_compute = vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(scratch_buffer)
                .offset(0)
                .size(vk::WHOLE_SIZE);
            device.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[to_transfer, scratch_to_compute],
                &[],
            );
            device
                .end_command_buffer(command)
                .map_err(|error| format!("execution graph end command buffer: {error}"))?;
            let wait = [acquire];
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let signal = [rendered];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(&wait)
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(std::slice::from_ref(&command))
                .signal_semaphores(&signal);
            device
                .queue_submit(queue, &[submit], vk::Fence::null())
                .map_err(|error| format!("execution graph queue submit: {error}"))?;
            let present = vk::PresentInfoKHR::default()
                .wait_semaphores(&signal)
                .swapchains(std::slice::from_ref(&swapchain.handle))
                .image_indices(std::slice::from_ref(&image_index));
            match swapchain_device.queue_present(queue, &present) {
                Ok(_) | Err(vk::Result::SUBOPTIMAL_KHR) => {}
                Err(error) => return Err(format!("execution graph present: {error}")),
            }
            device
                .queue_wait_idle(queue)
                .map_err(|error| format!("execution graph queue idle: {error}"))?;
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        device.device_wait_idle().ok();
        device.destroy_semaphore(acquire, None);
        device.destroy_semaphore(rendered, None);
        device.destroy_command_pool(command_pool, None);
        device.destroy_buffer(output, None);
        device.free_memory(output_memory, None);
        device.destroy_buffer(scratch_buffer, None);
        device.free_memory(scratch_memory, None);
        device.destroy_pipeline(pipeline, None);
        device.destroy_shader_module(module, None);
        device.destroy_pipeline_layout(pipeline_layout, None);
        device.destroy_descriptor_pool(descriptor_pool, None);
        device.destroy_descriptor_set_layout(set_layout, None);
        for framebuffer in swapchain.framebuffers {
            device.destroy_framebuffer(framebuffer, None);
        }
        device.destroy_render_pass(swapchain.render_pass, None);
        for view in swapchain.views {
            device.destroy_image_view(view, None);
        }
        swapchain_device.destroy_swapchain(swapchain.handle, None);
        device.destroy_device(None);
        surface_instance.destroy_surface(surface, None);
    }
    Ok(())
}

pub fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("probe error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
