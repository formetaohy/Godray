use crate::support::{pump_messages, running};
use crate::vk_support::{
    Win32Context, choose_surface_extent, choose_surface_format, create_color_render_pass,
    create_device, create_swapchain_framebuffers, create_swapchain_image_views, find_memory_type,
    win32_context,
};

use ash::vk;
struct Found {
    group: Vec<vk::PhysicalDevice>,
    physical: vk::PhysicalDevice,
    queue_family: u32,
}

fn supports_graphics_present(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    physical: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
) -> Option<u32> {
    let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
    for (index, family) in families.iter().enumerate() {
        let present = unsafe {
            surface_instance
                .get_physical_device_surface_support(physical, index as u32, surface)
                .ok()?
        };
        if family.queue_count >= 1
            && family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
            && present
        {
            return Some(index as u32);
        }
    }
    None
}

fn find_group(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<Found, String> {
    let count = unsafe { instance.enumerate_physical_device_groups_len() }
        .map_err(|error| format!("enumerate physical device groups: {error}"))?;
    if count == 0 {
        return Err("device group unsupported: no physical device groups".to_owned());
    }
    let mut properties = vec![vk::PhysicalDeviceGroupProperties::default(); count];
    unsafe { instance.enumerate_physical_device_groups(&mut properties) }
        .map_err(|error| format!("enumerate physical device groups: {error}"))?;
    for group in &properties {
        let members = group.physical_devices_as_slice();
        let Some(&physical) = members.first() else {
            continue;
        };
        if let Some(queue_family) =
            supports_graphics_present(instance, surface_instance, physical, surface)
        {
            return Ok(Found {
                group: members.to_vec(),
                physical,
                queue_family,
            });
        }
    }
    Err(
        "device group unsupported: no physical device group supports graphics and presentation"
            .to_owned(),
    )
}

fn pick_present_mode(
    modes: vk::DeviceGroupPresentModeFlagsKHR,
) -> Result<vk::DeviceGroupPresentModeFlagsKHR, String> {
    for mode in [
        vk::DeviceGroupPresentModeFlagsKHR::LOCAL,
        vk::DeviceGroupPresentModeFlagsKHR::REMOTE,
        vk::DeviceGroupPresentModeFlagsKHR::SUM,
        vk::DeviceGroupPresentModeFlagsKHR::LOCAL_MULTI_DEVICE,
    ] {
        if modes.contains(mode) {
            return Ok(mode);
        }
    }
    Err(format!(
        "device group unsupported: surface present modes are empty ({:#x})",
        modes.as_raw()
    ))
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(c"lampas-vk-device-group-probe", vk::API_VERSION_1_2)?;
    let found = find_group(&instance, &surface_instance, surface)?;
    let mut device_group_create =
        vk::DeviceGroupDeviceCreateInfo::default().physical_devices(&found.group);
    let device_extensions = [ash::khr::swapchain::NAME.as_ptr()];
    let (device, queue) = create_device(
        &instance,
        found.physical,
        found.queue_family,
        vk::DeviceCreateInfo::default()
            .enabled_extension_names(&device_extensions)
            .push_next(&mut device_group_create),
    )?;
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let modes = unsafe { swapchain_device.get_device_group_surface_present_modes(surface) }
        .map_err(|error| format!("vkGetDeviceGroupSurfacePresentModesKHR: {error}"))?;
    let present_mode = pick_present_mode(modes)?;
    let format = choose_surface_format(&surface_instance, found.physical, surface)?;
    let extent = choose_surface_extent(&surface_instance, found.physical, surface, 64, 64)?;
    let mut swapchain_group = vk::DeviceGroupSwapchainCreateInfoKHR::default().modes(present_mode);
    let swapchain_create = vk::SwapchainCreateInfoKHR::default()
        .surface(surface)
        .min_image_count(2)
        .image_format(format.format)
        .image_color_space(format.color_space)
        .image_extent(extent)
        .image_array_layers(1)
        .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
        .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
        .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
        .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
        .present_mode(vk::PresentModeKHR::FIFO)
        .clipped(true)
        .push_next(&mut swapchain_group);
    let swapchain = unsafe { swapchain_device.create_swapchain(&swapchain_create, None) }
        .map_err(|error| format!("vkCreateSwapchainKHR with device group modes: {error}"))?;
    let images = unsafe { swapchain_device.get_swapchain_images(swapchain) }
        .map_err(|error| format!("swapchain images: {error}"))?;
    let views = create_swapchain_image_views(&device, &images, format.format)?;
    let render_pass = create_color_render_pass(&device, format.format)?;
    let framebuffers = create_swapchain_framebuffers(&device, render_pass, &views, extent)?;
    let device_indices = [0u32];
    let buffer_create = vk::BufferCreateInfo::default()
        .size(256)
        .usage(vk::BufferUsageFlags::UNIFORM_BUFFER)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = unsafe { device.create_buffer(&buffer_create, None) }
        .map_err(|error| format!("buffer: {error}"))?;
    let buffer_requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let buffer_memory_type = find_memory_type(
        &instance,
        found.physical,
        &buffer_requirements,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let buffer_memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(buffer_requirements.size)
                .memory_type_index(buffer_memory_type),
            None,
        )
    }
    .map_err(|error| format!("buffer memory: {error}"))?;
    let mut buffer_group =
        vk::BindBufferMemoryDeviceGroupInfo::default().device_indices(&device_indices);
    let buffer_bind = vk::BindBufferMemoryInfo::default()
        .buffer(buffer)
        .memory(buffer_memory)
        .memory_offset(0)
        .push_next(&mut buffer_group);
    unsafe { device.bind_buffer_memory2(&[buffer_bind]) }
        .map_err(|error| format!("vkBindBufferMemory2 with device group: {error}"))?;
    let image_create = vk::ImageCreateInfo::default()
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
    let image = unsafe { device.create_image(&image_create, None) }
        .map_err(|error| format!("image: {error}"))?;
    let image_requirements = unsafe { device.get_image_memory_requirements(image) };
    let image_memory_type = find_memory_type(
        &instance,
        found.physical,
        &image_requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let image_memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(image_requirements.size)
                .memory_type_index(image_memory_type),
            None,
        )
    }
    .map_err(|error| format!("image memory: {error}"))?;
    let mut image_group =
        vk::BindImageMemoryDeviceGroupInfo::default().device_indices(&device_indices);
    let image_bind = vk::BindImageMemoryInfo::default()
        .image(image)
        .memory(image_memory)
        .memory_offset(0)
        .push_next(&mut image_group);
    unsafe { device.bind_image_memory2(&[image_bind]) }
        .map_err(|error| format!("vkBindImageMemory2 with device group: {error}"))?;
    let pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(found.queue_family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
            None,
        )
    }
    .map_err(|error| format!("command pool: {error}"))?;
    let buffers = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("command buffer: {error}"))?;
    let command_buffer = buffers[0];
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
            swapchain_device
                .acquire_next_image2(
                    &vk::AcquireNextImageInfoKHR::default()
                        .swapchain(swapchain)
                        .timeout(u64::MAX)
                        .semaphore(acquire_semaphore)
                        .fence(vk::Fence::null())
                        .device_mask(1),
                )
                .map_err(|error| format!("vkAcquireNextImage2KHR: {error}"))?
        };
        let area = vk::Rect2D {
            offset: vk::Offset2D { x: 0, y: 0 },
            extent,
        };
        let color = [(frames as f32 * 0.25) % 1.0, 0.25, 0.5, 1.0];
        let clear = vk::ClearValue {
            color: vk::ClearColorValue { float32: color },
        };
        unsafe {
            device
                .reset_command_pool(pool, vk::CommandPoolResetFlags::empty())
                .map_err(|error| format!("reset pool: {error}"))?;
            let mut group_begin = vk::DeviceGroupCommandBufferBeginInfo::default().device_mask(1);
            device
                .begin_command_buffer(
                    command_buffer,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)
                        .push_next(&mut group_begin),
                )
                .map_err(|error| format!("begin command buffer: {error}"))?;
            device.cmd_set_device_mask(command_buffer, 1);
            let mut group_pass = vk::DeviceGroupRenderPassBeginInfo::default()
                .device_mask(1)
                .device_render_areas(std::slice::from_ref(&area));
            let pass_begin = vk::RenderPassBeginInfo::default()
                .render_pass(render_pass)
                .framebuffer(framebuffers[image_index as usize])
                .render_area(area)
                .clear_values(std::slice::from_ref(&clear))
                .push_next(&mut group_pass);
            device.cmd_begin_render_pass(command_buffer, &pass_begin, vk::SubpassContents::INLINE);
            device.cmd_end_render_pass(command_buffer);
            device
                .end_command_buffer(command_buffer)
                .map_err(|error| format!("end command buffer: {error}"))?;
            let wait_indices = [0u32];
            let masks = [1u32];
            let signal_indices = [0u32];
            let mut group_submit = vk::DeviceGroupSubmitInfo::default()
                .wait_semaphore_device_indices(&wait_indices)
                .command_buffer_device_masks(&masks)
                .signal_semaphore_device_indices(&signal_indices);
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(std::slice::from_ref(&acquire_semaphore))
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(std::slice::from_ref(&command_buffer))
                .signal_semaphores(std::slice::from_ref(&render_semaphore))
                .push_next(&mut group_submit);
            device
                .queue_submit(queue, &[submit], vk::Fence::null())
                .map_err(|error| format!("queue submit with device group: {error}"))?;
            let present_masks = [1u32];
            let mut group_present = vk::DeviceGroupPresentInfoKHR::default()
                .device_masks(&present_masks)
                .mode(present_mode);
            let present = vk::PresentInfoKHR::default()
                .wait_semaphores(std::slice::from_ref(&render_semaphore))
                .swapchains(std::slice::from_ref(&swapchain))
                .image_indices(std::slice::from_ref(&image_index))
                .push_next(&mut group_present);
            match swapchain_device.queue_present(queue, &present) {
                Ok(_) | Err(vk::Result::SUBOPTIMAL_KHR) => {}
                Err(error) => return Err(format!("queue present with device group: {error}")),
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
