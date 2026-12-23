use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, create_device, create_standard_swapchain, find_memory_type,
    supports_extension, win32_context,
};

use ash::vk;
const INDEX_BUFFER_SIZE: u64 = 64;

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        if !supports_extension(instance, physical, ash::khr::maintenance5::NAME) {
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
                return Ok(Found {
                    physical,
                    queue_family: index as u32,
                });
            }
        }
    }
    Err("maintenance5 unsupported: no physical device exposes graphics presentation with VK_KHR_maintenance5".to_owned())
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(c"godray-vk-maintenance5-probe", vk::API_VERSION_1_2)?;
    let found = find_physical(&instance, &surface_instance, surface)?;
    let mut maintenance5_features =
        vk::PhysicalDeviceMaintenance5FeaturesKHR::default().maintenance5(true);
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        ash::khr::maintenance5::NAME.as_ptr(),
    ];
    let (device, queue) = create_device(
        &instance,
        found.physical,
        found.queue_family,
        vk::DeviceCreateInfo::default()
            .enabled_extension_names(&device_extensions)
            .push_next(&mut maintenance5_features),
    )?;
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let maintenance5 = ash::khr::maintenance5::Device::new(&instance, &device);
    let Swapchain {
        handle: swapchain,
        render_pass,
        framebuffers,
        extent: swapchain_extent,
        ..
    } = create_standard_swapchain(
        &device,
        &swapchain_device,
        &surface_instance,
        found.physical,
        surface,
    )?;
    let index_create = vk::BufferCreateInfo::default()
        .size(INDEX_BUFFER_SIZE)
        .usage(vk::BufferUsageFlags::INDEX_BUFFER | vk::BufferUsageFlags::TRANSFER_DST)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let index_buffer = unsafe { device.create_buffer(&index_create, None) }
        .map_err(|error| format!("index buffer: {error}"))?;
    let index_requirements = unsafe { device.get_buffer_memory_requirements(index_buffer) };
    let index_memory_type = find_memory_type(
        &instance,
        found.physical,
        &index_requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )
    .map_err(|error| format!("maintenance5 unsupported: {error}"))?;
    let index_memory = unsafe {
        device
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(index_requirements.size)
                    .memory_type_index(index_memory_type),
                None,
            )
            .map_err(|error| format!("index memory: {error}"))?
    };
    unsafe { device.bind_buffer_memory(index_buffer, index_memory, 0) }
        .map_err(|error| format!("bind index buffer: {error}"))?;
    let image_info = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .extent(vk::Extent3D {
            width: 64,
            height: 64,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let subresource = vk::ImageSubresource2KHR::default().image_subresource(vk::ImageSubresource {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        mip_level: 0,
        array_layer: 0,
    });
    let layout_info = vk::DeviceImageSubresourceInfoKHR::default()
        .create_info(&image_info)
        .subresource(&subresource);
    let mut layout = vk::SubresourceLayout2KHR::default();
    unsafe { maintenance5.get_device_image_subresource_layout(&layout_info, &mut layout) };
    if layout.subresource_layout.size < 64 * 64 * 4 || layout.subresource_layout.row_pitch < 64 * 4
    {
        return Err(format!(
            "maintenance5 unsupported: image subresource layout query returned {} bytes with pitch {}",
            layout.subresource_layout.size, layout.subresource_layout.row_pitch
        ));
    }
    let area_formats = [vk::Format::R8G8B8A8_UNORM];
    let area_info = vk::RenderingAreaInfoKHR::default()
        .color_attachment_formats(&area_formats)
        .depth_attachment_format(vk::Format::UNDEFINED)
        .stencil_attachment_format(vk::Format::UNDEFINED);
    let granularity = unsafe { maintenance5.get_rendering_area_granularity(&area_info) };
    if granularity.width == 0 || granularity.height == 0 {
        return Err("maintenance5 unsupported: rendering area granularity is zero".to_owned());
    }
    let command_pool = unsafe {
        device
            .create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(found.queue_family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )
            .map_err(|error| format!("command pool: {error}"))?
    };
    let command_buffer = unsafe {
        device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(command_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
            .map_err(|error| format!("command buffer: {error}"))?[0]
    };
    let acquire_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("acquire semaphore: {error}"))?;
    let render_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("render semaphore: {error}"))?;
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
            maintenance5.cmd_bind_index_buffer2(
                command_buffer,
                index_buffer,
                0,
                INDEX_BUFFER_SIZE,
                vk::IndexType::UINT16,
            );
            let color = if frames.is_multiple_of(2) {
                [0.25f32, 0.5, 0.75, 1.0]
            } else {
                [0.75f32, 0.5, 0.25, 1.0]
            };
            let clear = vk::ClearValue {
                color: vk::ClearColorValue { float32: color },
            };
            let pass_begin = vk::RenderPassBeginInfo::default()
                .render_pass(render_pass)
                .framebuffer(framebuffers[image_index as usize])
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: swapchain_extent,
                })
                .clear_values(std::slice::from_ref(&clear));
            device.cmd_begin_render_pass(command_buffer, &pass_begin, vk::SubpassContents::INLINE);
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
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        device.device_wait_idle().ok();
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
