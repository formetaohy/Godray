use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, create_device, create_standard_swapchain, find_memory_type,
    win32_context,
};

use ash::vk;
const BUFFER_SIZE: u64 = 256 * 1024;
const PATTERN_WORDS: usize = (BUFFER_SIZE / 4) as usize;
const CHANGED_INDEX: usize = 17_000;

fn pattern_word(index: usize, alternate: bool) -> u32 {
    let base = (index as u32).wrapping_mul(0x9E37_79B9) ^ 0x1234_5678;
    if alternate && index == CHANGED_INDEX {
        base ^ 0xFFFF_FFFF
    } else {
        base
    }
}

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
    Err("host write unsupported: no physical device exposes graphics presentation".to_owned())
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(c"lampas-vk-host-write-probe", vk::API_VERSION_1_2)?;
    let found = find_physical(&instance, &surface_instance, surface)?;
    let device_extensions = [ash::khr::swapchain::NAME.as_ptr()];
    let (device, queue) = create_device(
        &instance,
        found.physical,
        found.queue_family,
        vk::DeviceCreateInfo::default().enabled_extension_names(&device_extensions),
    )?;
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let Swapchain {
        extent: swapchain_extent,
        handle: swapchain,
        render_pass,
        framebuffers,
        ..
    } = create_standard_swapchain(
        &device,
        &swapchain_device,
        &surface_instance,
        found.physical,
        surface,
    )?;
    let buffer_create = vk::BufferCreateInfo::default()
        .size(BUFFER_SIZE)
        .usage(vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let input = unsafe { device.create_buffer(&buffer_create, None) }
        .map_err(|error| format!("input buffer: {error}"))?;
    let input_requirements = unsafe { device.get_buffer_memory_requirements(input) };
    let input_memory_type = find_memory_type(
        &instance,
        found.physical,
        &input_requirements,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )
    .map_err(|error| format!("host write unsupported: {error}"))?;
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().buffer(input);
    let input_memory = unsafe {
        device
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(input_requirements.size)
                    .memory_type_index(input_memory_type)
                    .push_next(&mut dedicated),
                None,
            )
            .map_err(|error| format!("input memory: {error}"))?
    };
    unsafe { device.bind_buffer_memory(input, input_memory, 0) }
        .map_err(|error| format!("bind input buffer: {error}"))?;
    let input_pointer = unsafe {
        device
            .map_memory(input_memory, 0, BUFFER_SIZE, vk::MemoryMapFlags::empty())
            .map_err(|error| format!("map input memory: {error}"))?
            .cast::<u32>()
    };
    unsafe {
        for index in 0..PATTERN_WORDS {
            input_pointer
                .add(index)
                .write_volatile(pattern_word(index, false));
        }
    }
    let output = unsafe { device.create_buffer(&buffer_create, None) }
        .map_err(|error| format!("output buffer: {error}"))?;
    let output_requirements = unsafe { device.get_buffer_memory_requirements(output) };
    let output_memory_type = find_memory_type(
        &instance,
        found.physical,
        &output_requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )
    .map_err(|error| format!("host write unsupported: {error}"))?;
    let output_memory = unsafe {
        device
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(output_requirements.size)
                    .memory_type_index(output_memory_type),
                None,
            )
            .map_err(|error| format!("output memory: {error}"))?
    };
    unsafe { device.bind_buffer_memory(output, output_memory, 0) }
        .map_err(|error| format!("bind output buffer: {error}"))?;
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
        if frames > 0 {
            let alternate = frames % 2 == 1;
            unsafe {
                input_pointer
                    .add(CHANGED_INDEX)
                    .write_volatile(pattern_word(CHANGED_INDEX, alternate));
            }
            let range = vk::MappedMemoryRange::default()
                .memory(input_memory)
                .offset((CHANGED_INDEX * 4) as u64)
                .size(4);
            let _ = unsafe { device.flush_mapped_memory_ranges(&[range]) };
        }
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
            device.cmd_copy_buffer(
                command_buffer,
                input,
                output,
                &[vk::BufferCopy::default()
                    .src_offset(0)
                    .dst_offset(0)
                    .size(BUFFER_SIZE)],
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
            let wait_stages =
                [vk::PipelineStageFlags::TRANSFER
                    | vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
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
        device.unmap_memory(input_memory);
        device.device_wait_idle().ok();
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
