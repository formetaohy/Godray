use std::ffi::{CStr, c_void};

use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, create_device, create_standard_swapchain, supports_extension,
    win32_context,
};

use ash::vk;

const EXTENSION: &CStr = c"VK_NV_video_encode_rate_limited_quantization_map";
const QUANTIZATION_EXTENSION: &CStr = c"VK_KHR_video_encode_quantization_map";
const QUANTIZATION_FEATURES_STRUCTURE_TYPE: i32 = 1_000_553_009;
const RATE_LIMITED_FEATURES_STRUCTURE_TYPE: i32 = 1_000_717_000;

#[repr(C)]
struct QuantizationMapFeatures {
    s_type: i32,
    p_next: *mut c_void,
    video_encode_quantization_map: u32,
}

#[repr(C)]
struct RateLimitedFeatures {
    s_type: i32,
    p_next: *mut c_void,
    video_encode_rate_limited_quantization_map: u32,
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
        if !supports_extension(instance, physical, ash::khr::video_queue::NAME)
            || !supports_extension(instance, physical, ash::khr::video_encode_queue::NAME)
            || !supports_extension(instance, physical, QUANTIZATION_EXTENSION)
            || !supports_extension(instance, physical, EXTENSION)
        {
            continue;
        }
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        let Some(queue_family) = families.iter().enumerate().find_map(|(index, family)| {
            let present = unsafe {
                surface_instance.get_physical_device_surface_support(
                    physical,
                    index as u32,
                    surface,
                )
            }
            .unwrap_or(false);
            (family.queue_count >= 1
                && family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                && present)
                .then_some(index as u32)
        }) else {
            continue;
        };
        return Ok(Found {
            physical,
            queue_family,
        });
    }
    Err(format!(
        "rate limited quantization map unsupported: no graphics presenting physical device exposes {} with {}",
        EXTENSION.to_string_lossy(),
        QUANTIZATION_EXTENSION.to_string_lossy()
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
        c"godray-vk-rate-limited-quantization-map-probe",
        vk::API_VERSION_1_3,
    )?;
    let found = find_physical(&instance, &surface_instance, surface)?;
    let mut rate_limited = RateLimitedFeatures {
        s_type: RATE_LIMITED_FEATURES_STRUCTURE_TYPE,
        p_next: std::ptr::null_mut(),
        video_encode_rate_limited_quantization_map: 0,
    };
    let mut quantization = QuantizationMapFeatures {
        s_type: QUANTIZATION_FEATURES_STRUCTURE_TYPE,
        p_next: (&mut rate_limited as *mut RateLimitedFeatures).cast(),
        video_encode_quantization_map: 0,
    };
    let mut features = vk::PhysicalDeviceFeatures2 {
        p_next: (&mut quantization as *mut QuantizationMapFeatures).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(found.physical, &mut features) };
    if quantization.video_encode_quantization_map == 0
        || rate_limited.video_encode_rate_limited_quantization_map == 0
    {
        return Err(format!(
            "rate limited quantization map unsupported: required feature of {} is not available",
            EXTENSION.to_string_lossy()
        ));
    }
    let mut quantization = QuantizationMapFeatures {
        s_type: QUANTIZATION_FEATURES_STRUCTURE_TYPE,
        p_next: std::ptr::null_mut(),
        video_encode_quantization_map: 1,
    };
    let mut rate_limited = RateLimitedFeatures {
        s_type: RATE_LIMITED_FEATURES_STRUCTURE_TYPE,
        p_next: (&mut quantization as *mut QuantizationMapFeatures).cast(),
        video_encode_rate_limited_quantization_map: 1,
    };
    let mut vulkan13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    vulkan13.p_next = (&mut rate_limited as *mut RateLimitedFeatures).cast();
    let extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        ash::khr::video_queue::NAME.as_ptr(),
        ash::khr::video_encode_queue::NAME.as_ptr(),
        QUANTIZATION_EXTENSION.as_ptr(),
        EXTENSION.as_ptr(),
    ];
    let mut create = vk::DeviceCreateInfo::default().enabled_extension_names(&extensions);
    create.p_next = (&raw const vulkan13).cast();
    let (device, queue) = create_device(&instance, found.physical, found.queue_family, create)?;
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
