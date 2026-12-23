use std::ffi::{CStr, c_char, c_void};

use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, align_up, create_address_buffer, create_device,
    create_standard_swapchain, supports_extension, win32_context,
};

use ash::vk;

const EXTENSION: &CStr = c"VK_ARM_performance_counters_by_region";
const FEATURES_STRUCTURE_TYPE: i32 = 1_000_605_000;
const PROPERTIES_STRUCTURE_TYPE: i32 = 1_000_605_001;
const COUNTER_STRUCTURE_TYPE: i32 = 1_000_605_002;
const DESCRIPTION_STRUCTURE_TYPE: i32 = 1_000_605_003;
const BEGIN_INFO_STRUCTURE_TYPE: i32 = 1_000_605_004;
const MAX_DESCRIPTION_SIZE: usize = 256;

#[repr(C)]
struct CountersByRegionFeatures {
    s_type: i32,
    p_next: *mut c_void,
    performance_counters_by_region: u32,
}

#[repr(C)]
struct CountersByRegionProperties {
    s_type: i32,
    p_next: *mut c_void,
    max_per_region_performance_counters: u32,
    performance_counter_region_size: vk::Extent2D,
    row_stride_alignment: u32,
    region_alignment: u32,
    identity_transform_order: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PerformanceCounter {
    s_type: i32,
    p_next: *mut c_void,
    counter_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PerformanceCounterDescription {
    s_type: i32,
    p_next: *mut c_void,
    flags: u32,
    name: [c_char; MAX_DESCRIPTION_SIZE],
}

#[repr(C)]
struct RenderPassCountersBeginInfo {
    s_type: i32,
    p_next: *const c_void,
    counter_address_count: u32,
    p_counter_addresses: *const vk::DeviceAddress,
    serialize_regions: u32,
    counter_index_count: u32,
    p_counter_indices: *const u32,
}

type FnEnumerateCounters = unsafe extern "system" fn(
    vk::PhysicalDevice,
    u32,
    *mut u32,
    *mut PerformanceCounter,
    *mut PerformanceCounterDescription,
) -> vk::Result;

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
    counter_id: u32,
    max_counters: u32,
    region: vk::Extent2D,
    row_stride_alignment: u32,
    region_alignment: u32,
}

fn find_physical(
    instance: &ash::Instance,
    entry: &ash::Entry,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<Found, String> {
    let pointer = unsafe {
        entry.get_instance_proc_addr(
            instance.handle(),
            c"vkEnumeratePhysicalDeviceQueueFamilyPerformanceCountersByRegionARM".as_ptr(),
        )
    }
    .ok_or_else(|| {
        format!(
            "performance counters by region unsupported: {} enumeration function is unavailable",
            EXTENSION.to_string_lossy()
        )
    })?;
    let enumerate: FnEnumerateCounters = unsafe { std::mem::transmute_copy(&pointer) };
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        if !supports_extension(instance, physical, EXTENSION) {
            continue;
        }
        let mut features = CountersByRegionFeatures {
            s_type: FEATURES_STRUCTURE_TYPE,
            p_next: std::ptr::null_mut(),
            performance_counters_by_region: 0,
        };
        let mut features2 = vk::PhysicalDeviceFeatures2 {
            p_next: (&mut features as *mut CountersByRegionFeatures).cast(),
            ..Default::default()
        };
        unsafe { instance.get_physical_device_features2(physical, &mut features2) };
        if features.performance_counters_by_region == 0 {
            continue;
        }
        let mut properties = CountersByRegionProperties {
            s_type: PROPERTIES_STRUCTURE_TYPE,
            p_next: std::ptr::null_mut(),
            max_per_region_performance_counters: 0,
            performance_counter_region_size: vk::Extent2D::default(),
            row_stride_alignment: 0,
            region_alignment: 0,
            identity_transform_order: 0,
        };
        let mut properties2 = vk::PhysicalDeviceProperties2 {
            p_next: (&mut properties as *mut CountersByRegionProperties).cast(),
            ..Default::default()
        };
        unsafe { instance.get_physical_device_properties2(physical, &mut properties2) };
        if properties.max_per_region_performance_counters == 0
            || properties.performance_counter_region_size.width == 0
            || properties.performance_counter_region_size.height == 0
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
            if family.queue_count < 1
                || !family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                || !present
            {
                continue;
            }
            let mut count = 0u32;
            let result = unsafe {
                enumerate(
                    physical,
                    index as u32,
                    &mut count,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if (result != vk::Result::SUCCESS && result != vk::Result::INCOMPLETE) || count == 0 {
                continue;
            }
            let mut counters = vec![
                PerformanceCounter {
                    s_type: COUNTER_STRUCTURE_TYPE,
                    p_next: std::ptr::null_mut(),
                    counter_id: 0,
                };
                count as usize
            ];
            let mut descriptions = vec![
                PerformanceCounterDescription {
                    s_type: DESCRIPTION_STRUCTURE_TYPE,
                    p_next: std::ptr::null_mut(),
                    flags: 0,
                    name: [0; MAX_DESCRIPTION_SIZE],
                };
                count as usize
            ];
            let result = unsafe {
                enumerate(
                    physical,
                    index as u32,
                    &mut count,
                    counters.as_mut_ptr(),
                    descriptions.as_mut_ptr(),
                )
            };
            if (result != vk::Result::SUCCESS && result != vk::Result::INCOMPLETE) || count == 0 {
                continue;
            }
            return Ok(Found {
                physical,
                queue_family: index as u32,
                counter_id: counters[0].counter_id,
                max_counters: properties.max_per_region_performance_counters,
                region: properties.performance_counter_region_size,
                row_stride_alignment: properties.row_stride_alignment.max(1),
                region_alignment: properties.region_alignment.max(1),
            });
        }
    }
    Err(format!(
        "performance counters by region unsupported: no graphics presenting physical device exposes {} counters",
        EXTENSION.to_string_lossy()
    ))
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(c"godray-vk-counters-by-region-probe", vk::API_VERSION_1_3)?;
    let found = find_physical(&instance, &entry, &surface_instance, surface)?;
    let mut features = CountersByRegionFeatures {
        s_type: FEATURES_STRUCTURE_TYPE,
        p_next: std::ptr::null_mut(),
        performance_counters_by_region: 1,
    };
    let mut vulkan12 = vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true);
    vulkan12.p_next = (&mut features as *mut CountersByRegionFeatures).cast();
    let extensions = [ash::khr::swapchain::NAME.as_ptr(), EXTENSION.as_ptr()];
    let mut create = vk::DeviceCreateInfo::default().enabled_extension_names(&extensions);
    create.p_next = (&raw const vulkan12).cast();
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
    let columns = u64::from(swapchain_extent.width)
        .div_ceil(u64::from(found.region.width))
        .max(1);
    let rows = u64::from(swapchain_extent.height)
        .div_ceil(u64::from(found.region.height))
        .max(1);
    let row_span = align_up(
        columns.saturating_mul(align_up(4, u64::from(found.region_alignment))),
        u64::from(found.row_stride_alignment),
    );
    let size = row_span.saturating_mul(rows).max(1);
    let (buffer, memory, address) = create_address_buffer(
        &instance,
        found.physical,
        &device,
        size,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let addresses = [address];
    let indices = [found.counter_id];
    let counters = RenderPassCountersBeginInfo {
        s_type: BEGIN_INFO_STRUCTURE_TYPE,
        p_next: std::ptr::null(),
        counter_address_count: 1,
        p_counter_addresses: addresses.as_ptr(),
        serialize_regions: 0,
        counter_index_count: found.max_counters.min(1),
        p_counter_indices: indices.as_ptr(),
    };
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
            let mut pass_begin = vk::RenderPassBeginInfo::default()
                .render_pass(render_pass)
                .framebuffer(framebuffers[image_index as usize])
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: swapchain_extent,
                })
                .clear_values(std::slice::from_ref(&clear));
            pass_begin.p_next = (&raw const counters).cast();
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
        device.destroy_buffer(buffer, None);
        device.free_memory(memory, None);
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
