use crate::spirv;
use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, create_address_buffer, create_device, create_standard_swapchain,
    has_extension, win32_context,
};
use std::ffi::{CStr, c_void};

use ash::vk;

const EXTENSION: &CStr = c"VK_KHR_device_address_commands";
const FEATURE_STRUCTURE_TYPE: i32 = 1_000_318_006;
const COPY_MEMORY_INFO: i32 = 1_000_318_001;
const DEVICE_MEMORY_COPY: i32 = 1_000_318_000;
const BIND_INDEX_BUFFER3_INFO: i32 = 1_000_318_007;
const BIND_VERTEX_BUFFER3_INFO: i32 = 1_000_318_008;
const DRAW_INDIRECT2_INFO: i32 = 1_000_318_009;
const FULLY_BOUND: u32 = 0x2;

#[repr(C)]
struct DeviceAddressCommandsFeatures {
    s_type: i32,
    p_next: *const c_void,
    device_address_commands: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DeviceAddressRange {
    address: vk::DeviceAddress,
    size: vk::DeviceSize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct StridedDeviceAddressRange {
    address: vk::DeviceAddress,
    size: vk::DeviceSize,
    stride: vk::DeviceSize,
}

#[repr(C)]
struct BindIndexBuffer3Info {
    s_type: i32,
    p_next: *const c_void,
    address_range: DeviceAddressRange,
    address_flags: u32,
    index_type: i32,
}

#[repr(C)]
struct BindVertexBuffer3Info {
    s_type: i32,
    p_next: *const c_void,
    set_stride: u32,
    address_range: StridedDeviceAddressRange,
    address_flags: u32,
}

#[repr(C)]
struct DrawIndirect2Info {
    s_type: i32,
    p_next: *const c_void,
    address_range: StridedDeviceAddressRange,
    address_flags: u32,
    draw_count: u32,
}

#[repr(C)]
struct DeviceMemoryCopy {
    s_type: i32,
    p_next: *const c_void,
    source_range: DeviceAddressRange,
    source_flags: u32,
    destination_range: DeviceAddressRange,
    destination_flags: u32,
}

#[repr(C)]
struct CopyDeviceMemoryInfo {
    s_type: i32,
    p_next: *const c_void,
    region_count: u32,
    regions: *const DeviceMemoryCopy,
}

type CmdBindIndexBuffer3 =
    unsafe extern "system" fn(vk::CommandBuffer, *const BindIndexBuffer3Info);
type CmdBindVertexBuffers3 =
    unsafe extern "system" fn(vk::CommandBuffer, u32, u32, *const BindVertexBuffer3Info);
type CmdDrawIndexedIndirect2 =
    unsafe extern "system" fn(vk::CommandBuffer, *const DrawIndirect2Info);
type CmdUpdateMemory = unsafe extern "system" fn(
    vk::CommandBuffer,
    *const DeviceAddressRange,
    u32,
    vk::DeviceSize,
    *const c_void,
);
type CmdFillMemory =
    unsafe extern "system" fn(vk::CommandBuffer, *const DeviceAddressRange, u32, u32);
type CmdCopyMemory = unsafe extern "system" fn(vk::CommandBuffer, *const CopyDeviceMemoryInfo);

fn load<T: Copy>(instance: &ash::Instance, device: vk::Device, name: &CStr) -> Result<T, String> {
    let pointer = unsafe { instance.get_device_proc_addr(device, name.as_ptr()) }
        .ok_or_else(|| format!("{:?} is unavailable", name))?;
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
        if !has_extension(instance, physical, ash::khr::swapchain::NAME)?
            || !has_extension(instance, physical, EXTENSION)?
        {
            continue;
        }
        let mut address = DeviceAddressCommandsFeatures {
            s_type: FEATURE_STRUCTURE_TYPE,
            p_next: std::ptr::null(),
            device_address_commands: 0,
        };
        let mut vulkan12 = vk::PhysicalDeviceVulkan12Features {
            p_next: (&mut address as *mut DeviceAddressCommandsFeatures).cast(),
            ..Default::default()
        };
        let mut features = vk::PhysicalDeviceFeatures2 {
            p_next: (&mut vulkan12 as *mut vk::PhysicalDeviceVulkan12Features).cast(),
            ..Default::default()
        };
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        if address.device_address_commands != vk::TRUE || vulkan12.buffer_device_address != vk::TRUE
        {
            continue;
        }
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
            if family.queue_count >= 1
                && family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                && present
            {
                return Ok((physical, index as u32));
            }
        }
    }
    Err(format!(
        "device address commands unsupported: no physical device exposes graphics presentation with {} and buffer device addresses",
        EXTENSION.to_string_lossy()
    ))
}

fn run() -> Result<(), String> {
    let vert = spirv::spirv("vk_dgc_vert")?;
    let frag = spirv::spirv("vk_dgc_frag")?;
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(
        c"lampas-vk-device-address-commands-probe",
        vk::API_VERSION_1_2,
    )?;
    let (physical, queue_family) = find_physical(&instance, &surface_instance, surface)?;
    let mut address = DeviceAddressCommandsFeatures {
        s_type: FEATURE_STRUCTURE_TYPE,
        p_next: std::ptr::null(),
        device_address_commands: 1,
    };
    let vulkan12 = vk::PhysicalDeviceVulkan12Features {
        p_next: (&mut address as *mut DeviceAddressCommandsFeatures).cast(),
        ..vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true)
    };
    let extensions = [ash::khr::swapchain::NAME.as_ptr(), EXTENSION.as_ptr()];
    let mut create = vk::DeviceCreateInfo::default().enabled_extension_names(&extensions);
    create.p_next = (&vulkan12 as *const vk::PhysicalDeviceVulkan12Features).cast();
    let (device, queue) = create_device(&instance, physical, queue_family, create)?;
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let Swapchain {
        handle: swapchain,
        render_pass,
        framebuffers,
        extent,
        ..
    } = create_standard_swapchain(
        &device,
        &swapchain_device,
        &surface_instance,
        physical,
        surface,
    )?;
    let device_address = vk::MemoryPropertyFlags::DEVICE_LOCAL;
    let (vertex_buffer, _vertex_memory, vertex_address) = create_address_buffer(
        &instance,
        physical,
        &device,
        48,
        vk::BufferUsageFlags::VERTEX_BUFFER
            | vk::BufferUsageFlags::TRANSFER_DST
            | vk::BufferUsageFlags::INDIRECT_BUFFER,
        device_address,
    )?;
    let (index_buffer, _index_memory, index_address) = create_address_buffer(
        &instance,
        physical,
        &device,
        12,
        vk::BufferUsageFlags::INDEX_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
        device_address,
    )?;
    let (indirect_buffer, _indirect_memory, indirect_address) = create_address_buffer(
        &instance,
        physical,
        &device,
        20,
        vk::BufferUsageFlags::INDIRECT_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
        device_address,
    )?;
    let (fill_buffer, _fill_memory, fill_address) = create_address_buffer(
        &instance,
        physical,
        &device,
        16,
        vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC,
        device_address,
    )?;
    let (copy_buffer, _copy_memory, copy_address) = create_address_buffer(
        &instance,
        physical,
        &device,
        16,
        vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC,
        device_address,
    )?;
    let vert_module = unsafe {
        device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&vert), None)
    }
    .map_err(|error| format!("vertex shader module: {error}"))?;
    let frag_module = unsafe {
        device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&frag), None)
    }
    .map_err(|error| format!("fragment shader module: {error}"))?;
    let pipeline_layout =
        unsafe { device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default(), None) }
            .map_err(|error| format!("pipeline layout: {error}"))?;
    let stages = [
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vert_module)
            .name(c"main"),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(frag_module)
            .name(c"main"),
    ];
    let vertex_binding = vk::VertexInputBindingDescription::default()
        .binding(0)
        .stride(16)
        .input_rate(vk::VertexInputRate::VERTEX);
    let vertex_attribute = vk::VertexInputAttributeDescription::default()
        .location(0)
        .binding(0)
        .format(vk::Format::R32G32B32A32_SFLOAT)
        .offset(0);
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(std::slice::from_ref(&vertex_binding))
        .vertex_attribute_descriptions(std::slice::from_ref(&vertex_attribute));
    let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::Viewport::default()
        .width(extent.width as f32)
        .height(extent.height as f32)
        .min_depth(0.0)
        .max_depth(1.0);
    let scissor = vk::Rect2D::default().extent(extent);
    let viewport_state = vk::PipelineViewportStateCreateInfo::default()
        .viewports(std::slice::from_ref(&viewport))
        .scissors(std::slice::from_ref(&scissor));
    let rasterization = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let blend_attachment = vk::PipelineColorBlendAttachmentState::default().color_write_mask(
        vk::ColorComponentFlags::R | vk::ColorComponentFlags::G | vk::ColorComponentFlags::B,
    );
    let color_blend = vk::PipelineColorBlendStateCreateInfo::default()
        .attachments(std::slice::from_ref(&blend_attachment));
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic_state =
        vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let pipeline_info = [vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&input_assembly)
        .viewport_state(&viewport_state)
        .rasterization_state(&rasterization)
        .multisample_state(&multisample)
        .color_blend_state(&color_blend)
        .dynamic_state(&dynamic_state)
        .layout(pipeline_layout)
        .render_pass(render_pass)
        .subpass(0)];
    let pipeline = unsafe {
        device.create_graphics_pipelines(vk::PipelineCache::null(), &pipeline_info, None)
    }
    .map_err(|(_, error)| format!("graphics pipeline: {error}"))?[0];
    let command_pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(queue_family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
            None,
        )
    }
    .map_err(|error| format!("command pool: {error}"))?;
    let command_buffer = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("command buffer: {error}"))?[0];
    let acquire_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("acquire semaphore: {error}"))?;
    let render_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("render semaphore: {error}"))?;
    let bind_index_buffer3: CmdBindIndexBuffer3 =
        load(&instance, device.handle(), c"vkCmdBindIndexBuffer3KHR")?;
    let bind_vertex_buffers3: CmdBindVertexBuffers3 =
        load(&instance, device.handle(), c"vkCmdBindVertexBuffers3KHR")?;
    let draw_indexed_indirect2: CmdDrawIndexedIndirect2 =
        load(&instance, device.handle(), c"vkCmdDrawIndexedIndirect2KHR")?;
    let update_memory: CmdUpdateMemory = load(&instance, device.handle(), c"vkCmdUpdateMemoryKHR")?;
    let fill_memory: CmdFillMemory = load(&instance, device.handle(), c"vkCmdFillMemoryKHR")?;
    let copy_memory: CmdCopyMemory = load(&instance, device.handle(), c"vkCmdCopyMemoryKHR")?;
    let vertex_bytes: Vec<u8> = [
        -1.0f32, -1.0, 0.0, 1.0, 3.0, -1.0, 0.0, 1.0, -1.0, 3.0, 0.0, 1.0,
    ]
    .iter()
    .flat_map(|value| value.to_le_bytes())
    .collect();
    let index_bytes: Vec<u8> = [0u32, 1, 2]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let indirect_bytes: Vec<u8> = [3u32, 1, 0, 0, 0]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
        pump_messages();
        let (image_index, _) = unsafe {
            swapchain_device.acquire_next_image(
                swapchain,
                u64::MAX,
                acquire_semaphore,
                vk::Fence::null(),
            )
        }
        .map_err(|error| format!("acquire: {error}"))?;
        unsafe {
            device
                .reset_command_pool(command_pool, vk::CommandPoolResetFlags::empty())
                .map_err(|error| format!("reset command pool: {error}"))?;
            device
                .begin_command_buffer(
                    command_buffer,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("begin command buffer: {error}"))?;
            update_memory(
                command_buffer,
                &DeviceAddressRange {
                    address: vertex_address,
                    size: vertex_bytes.len() as u64,
                },
                FULLY_BOUND,
                vertex_bytes.len() as u64,
                vertex_bytes.as_ptr().cast(),
            );
            update_memory(
                command_buffer,
                &DeviceAddressRange {
                    address: index_address,
                    size: index_bytes.len() as u64,
                },
                FULLY_BOUND,
                index_bytes.len() as u64,
                index_bytes.as_ptr().cast(),
            );
            update_memory(
                command_buffer,
                &DeviceAddressRange {
                    address: indirect_address,
                    size: indirect_bytes.len() as u64,
                },
                FULLY_BOUND,
                indirect_bytes.len() as u64,
                indirect_bytes.as_ptr().cast(),
            );
            let fill_range = DeviceAddressRange {
                address: fill_address,
                size: 16,
            };
            fill_memory(command_buffer, &fill_range, FULLY_BOUND, 0x1122_3344);
            let transfer = vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE);
            device.cmd_pipeline_barrier(
                command_buffer,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[transfer],
                &[],
                &[],
            );
            let copy = CopyDeviceMemoryInfo {
                s_type: COPY_MEMORY_INFO,
                p_next: std::ptr::null(),
                region_count: 1,
                regions: &DeviceMemoryCopy {
                    s_type: DEVICE_MEMORY_COPY,
                    p_next: std::ptr::null(),
                    source_range: fill_range,
                    source_flags: FULLY_BOUND,
                    destination_range: DeviceAddressRange {
                        address: copy_address,
                        size: 16,
                    },
                    destination_flags: FULLY_BOUND,
                },
            };
            copy_memory(command_buffer, &copy);
            let draw_barrier = vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::MEMORY_WRITE)
                .dst_access_mask(vk::AccessFlags::MEMORY_READ);
            device.cmd_pipeline_barrier(
                command_buffer,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::VERTEX_INPUT
                    | vk::PipelineStageFlags::DRAW_INDIRECT
                    | vk::PipelineStageFlags::VERTEX_SHADER,
                vk::DependencyFlags::empty(),
                &[draw_barrier],
                &[],
                &[],
            );
            let clear_value = if frames.is_multiple_of(2) {
                [0.05f32, 0.1, 0.2, 1.0]
            } else {
                [0.2f32, 0.1, 0.05, 1.0]
            };
            let clear = vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: clear_value,
                },
            };
            let pass_begin = vk::RenderPassBeginInfo::default()
                .render_pass(render_pass)
                .framebuffer(framebuffers[image_index as usize])
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent,
                })
                .clear_values(std::slice::from_ref(&clear));
            device.cmd_begin_render_pass(command_buffer, &pass_begin, vk::SubpassContents::INLINE);
            device.cmd_bind_pipeline(command_buffer, vk::PipelineBindPoint::GRAPHICS, pipeline);
            device.cmd_set_viewport(command_buffer, 0, &[viewport]);
            device.cmd_set_scissor(command_buffer, 0, &[scissor]);
            let vertex_info = BindVertexBuffer3Info {
                s_type: BIND_VERTEX_BUFFER3_INFO,
                p_next: std::ptr::null(),
                set_stride: 0,
                address_range: StridedDeviceAddressRange {
                    address: vertex_address,
                    size: vertex_bytes.len() as u64,
                    stride: 16,
                },
                address_flags: FULLY_BOUND,
            };
            bind_vertex_buffers3(command_buffer, 0, 1, &vertex_info);
            let index_info = BindIndexBuffer3Info {
                s_type: BIND_INDEX_BUFFER3_INFO,
                p_next: std::ptr::null(),
                address_range: DeviceAddressRange {
                    address: index_address,
                    size: index_bytes.len() as u64,
                },
                address_flags: FULLY_BOUND,
                index_type: vk::IndexType::UINT32.as_raw(),
            };
            bind_index_buffer3(command_buffer, &index_info);
            let draw_info = DrawIndirect2Info {
                s_type: DRAW_INDIRECT2_INFO,
                p_next: std::ptr::null(),
                address_range: StridedDeviceAddressRange {
                    address: indirect_address,
                    size: indirect_bytes.len() as u64,
                    stride: indirect_bytes.len() as u64,
                },
                address_flags: FULLY_BOUND,
                draw_count: 1,
            };
            draw_indexed_indirect2(command_buffer, &draw_info);
            device.cmd_end_render_pass(command_buffer);
            device
                .end_command_buffer(command_buffer)
                .map_err(|error| format!("end command buffer: {error}"))?;
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(std::slice::from_ref(&acquire_semaphore))
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(std::slice::from_ref(&command_buffer))
                .signal_semaphores(std::slice::from_ref(&render_semaphore));
            device
                .queue_submit(queue, &[submit], vk::Fence::null())
                .map_err(|error| format!("submit: {error}"))?;
            let present = vk::PresentInfoKHR::default()
                .wait_semaphores(std::slice::from_ref(&render_semaphore))
                .swapchains(std::slice::from_ref(&swapchain))
                .image_indices(std::slice::from_ref(&image_index));
            match swapchain_device.queue_present(queue, &present) {
                Ok(_) | Err(vk::Result::SUBOPTIMAL_KHR) => {}
                Err(error) => return Err(format!("present: {error}")),
            }
            device
                .queue_wait_idle(queue)
                .map_err(|error| format!("queue idle: {error}"))?;
        }
        frames += 1;
        std::thread::sleep(std::time::Duration::from_millis(20));
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        device.device_wait_idle().ok();
        device.destroy_semaphore(acquire_semaphore, None);
        device.destroy_semaphore(render_semaphore, None);
        device.destroy_command_pool(command_pool, None);
        device.destroy_pipeline(pipeline, None);
        device.destroy_pipeline_layout(pipeline_layout, None);
        device.destroy_shader_module(vert_module, None);
        device.destroy_shader_module(frag_module, None);
        device.destroy_buffer(vertex_buffer, None);
        device.destroy_buffer(index_buffer, None);
        device.destroy_buffer(indirect_buffer, None);
        device.destroy_buffer(fill_buffer, None);
        device.destroy_buffer(copy_buffer, None);
        device.destroy_device(None);
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
