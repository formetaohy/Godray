use std::ffi::CStr;

use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, create_standard_swapchain, supports_extension, win32_context,
};

use ash::vk::{self, Handle};

const EXTENSION: &CStr = c"VK_KHR_internally_synchronized_queues";
const FEATURE_STRUCTURE_TYPE: i32 = 1_000_504_000;
const INTERNALLY_SYNCHRONIZED_BIT_KHR: u32 = 4;

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
}

#[repr(C)]
struct InternallySynchronizedQueuesFeatures {
    s_type: i32,
    p_next: *mut std::ffi::c_void,
    internally_synchronized_queues: u32,
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        if !supports_extension(instance, physical, EXTENSION) {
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
    Err(format!(
        "internally synchronized queues unsupported: no physical device exposes graphics presentation with {}",
        EXTENSION.to_string_lossy()
    ))
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(
        c"godray-vk-internally-synchronized-queues-probe",
        (1 << 22) | (4 << 12),
    )?;
    let found = find_physical(&instance, &surface_instance, surface)?;
    let mut features = InternallySynchronizedQueuesFeatures {
        s_type: FEATURE_STRUCTURE_TYPE,
        p_next: std::ptr::null_mut(),
        internally_synchronized_queues: 0,
    };
    let mut features2 = vk::PhysicalDeviceFeatures2 {
        p_next: (&mut features as *mut InternallySynchronizedQueuesFeatures).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(found.physical, &mut features2) };
    if features.internally_synchronized_queues == 0 {
        return Err(format!(
            "internally synchronized queues unsupported: {} feature is not available",
            EXTENSION.to_string_lossy()
        ));
    }
    features.internally_synchronized_queues = 1;
    let priorities = [1.0f32];
    let mut queue_create = vk::DeviceQueueCreateInfo::default()
        .flags(vk::DeviceQueueCreateFlags::from_raw(
            INTERNALLY_SYNCHRONIZED_BIT_KHR,
        ))
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities);
    queue_create.queue_count = 1;
    let device_extensions = [ash::khr::swapchain::NAME.as_ptr(), EXTENSION.as_ptr()];
    let mut device_create = vk::DeviceCreateInfo::default()
        .enabled_extension_names(&device_extensions)
        .queue_create_infos(std::slice::from_ref(&queue_create));
    device_create.p_next = (&features as *const InternallySynchronizedQueuesFeatures).cast();
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue_info = vk::DeviceQueueInfo2::default()
        .flags(vk::DeviceQueueCreateFlags::from_raw(
            INTERNALLY_SYNCHRONIZED_BIT_KHR,
        ))
        .queue_family_index(found.queue_family)
        .queue_index(0);
    let queue = unsafe { device.get_device_queue2(&queue_info) };
    if queue.is_null() {
        return Err("internally synchronized queues unsupported: queue handle is null".to_owned());
    }
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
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
        device.destroy_device(None);
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
