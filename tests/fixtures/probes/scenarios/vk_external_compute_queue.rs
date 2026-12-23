use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, create_device, create_standard_swapchain, win32_context,
};
use std::ffi::{CStr, CString, c_void};

use ash::vk::{self, Handle};
const EXTERNAL_COMPUTE_QUEUE_DEVICE_CREATE_INFO_NV: i32 = 1_000_556_000;
const EXTERNAL_COMPUTE_QUEUE_CREATE_INFO_NV: i32 = 1_000_556_001;
const EXTERNAL_COMPUTE_QUEUE_DATA_PARAMS_NV: i32 = 1_000_556_002;
const PHYSICAL_DEVICE_EXTERNAL_COMPUTE_QUEUE_PROPERTIES_NV: i32 = 1_000_556_003;

#[repr(C)]
struct ExternalComputeQueueDeviceCreateInfoNv {
    s_type: i32,
    p_next: *const c_void,
    reserved_external_queues: u32,
}

#[repr(C)]
struct ExternalComputeQueueCreateInfoNv {
    s_type: i32,
    p_next: *const c_void,
    preferred_queue: u64,
}

#[repr(C)]
struct ExternalComputeQueueDataParamsNv {
    s_type: i32,
    p_next: *const c_void,
    device_index: u32,
}

#[repr(C)]
struct PhysicalDeviceExternalComputeQueuePropertiesNv {
    s_type: i32,
    p_next: *mut c_void,
    external_data_size: u32,
    max_external_queues: u32,
}

type CreateExternalComputeQueueNv = unsafe extern "system" fn(
    vk::Device,
    *const ExternalComputeQueueCreateInfoNv,
    *const c_void,
    *mut u64,
) -> vk::Result;
type DestroyExternalComputeQueueNv = unsafe extern "system" fn(vk::Device, u64, *const c_void);
type GetExternalComputeQueueDataNv =
    unsafe extern "system" fn(u64, *mut ExternalComputeQueueDataParamsNv, *mut c_void);

const _: () = {
    assert!(std::mem::size_of::<ExternalComputeQueueDeviceCreateInfoNv>() == 24);
    assert!(std::mem::size_of::<ExternalComputeQueueCreateInfoNv>() == 24);
    assert!(std::mem::size_of::<ExternalComputeQueueDataParamsNv>() == 24);
    assert!(std::mem::size_of::<PhysicalDeviceExternalComputeQueuePropertiesNv>() == 24);
};

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<
    (
        vk::PhysicalDevice,
        u32,
        PhysicalDeviceExternalComputeQueuePropertiesNv,
    ),
    String,
> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        let extensions = unsafe { instance.enumerate_device_extension_properties(physical) }
            .map_err(|error| format!("device extensions: {error}"))?;
        let has = |name: &str| {
            extensions.iter().any(|extension| {
                unsafe { CStr::from_ptr(extension.extension_name.as_ptr()) }.to_bytes()
                    == name.as_bytes()
            })
        };
        if !has("VK_NV_external_compute_queue") || !has("VK_KHR_swapchain") {
            continue;
        }
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        let Some((family_index, _)) = families.iter().enumerate().find(|(index, family)| {
            let present = unsafe {
                surface_instance.get_physical_device_surface_support(
                    physical,
                    *index as u32,
                    surface,
                )
            }
            .unwrap_or(false);
            family.queue_count >= 1
                && family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                && family.queue_flags.contains(vk::QueueFlags::COMPUTE)
                && present
        }) else {
            continue;
        };
        let mut properties = PhysicalDeviceExternalComputeQueuePropertiesNv {
            s_type: PHYSICAL_DEVICE_EXTERNAL_COMPUTE_QUEUE_PROPERTIES_NV,
            p_next: std::ptr::null_mut(),
            external_data_size: 0,
            max_external_queues: 0,
        };
        let mut properties2 = vk::PhysicalDeviceProperties2 {
            p_next: (&mut properties as *mut PhysicalDeviceExternalComputeQueuePropertiesNv).cast(),
            ..Default::default()
        };
        unsafe {
            instance.get_physical_device_properties2(physical, &mut properties2);
        }
        if properties.external_data_size == 0 || properties.max_external_queues == 0 {
            continue;
        }
        return Ok((physical, family_index as u32, properties));
    }
    Err("external compute queue unsupported: no physical device supports VK_NV_external_compute_queue and presentation".to_owned())
}

fn load<T: Copy>(instance: &ash::Instance, device: vk::Device, name: &CStr) -> Result<T, String> {
    let pointer = unsafe { instance.get_device_proc_addr(device, name.as_ptr()) }
        .ok_or_else(|| format!("{} is unavailable", name.to_string_lossy()))?;
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(
        c"godray-vk-external-compute-queue-probe",
        vk::API_VERSION_1_2,
    )?;
    let (physical, queue_family, properties) =
        find_physical(&instance, &surface_instance, surface)?;
    let device_extensions = [
        CString::new("VK_KHR_swapchain").unwrap(),
        CString::new("VK_NV_external_compute_queue").unwrap(),
    ];
    let extension_pointers: Vec<*const i8> = device_extensions
        .iter()
        .map(|extension| extension.as_ptr())
        .collect();
    let mut external_create = ExternalComputeQueueDeviceCreateInfoNv {
        s_type: EXTERNAL_COMPUTE_QUEUE_DEVICE_CREATE_INFO_NV,
        p_next: std::ptr::null(),
        reserved_external_queues: 1,
    };
    let mut device_create =
        vk::DeviceCreateInfo::default().enabled_extension_names(&extension_pointers);
    device_create.p_next =
        (&mut external_create as *mut ExternalComputeQueueDeviceCreateInfoNv).cast();
    let (device, queue) = create_device(&instance, physical, queue_family, device_create)?;
    let create_external: CreateExternalComputeQueueNv = load(
        &instance,
        device.handle(),
        c"vkCreateExternalComputeQueueNV",
    )?;
    let destroy_external: DestroyExternalComputeQueueNv = load(
        &instance,
        device.handle(),
        c"vkDestroyExternalComputeQueueNV",
    )?;
    let get_data: GetExternalComputeQueueDataNv = load(
        &instance,
        device.handle(),
        c"vkGetExternalComputeQueueDataNV",
    )?;
    let queue_info = ExternalComputeQueueCreateInfoNv {
        s_type: EXTERNAL_COMPUTE_QUEUE_CREATE_INFO_NV,
        p_next: std::ptr::null(),
        preferred_queue: queue.as_raw(),
    };
    let mut external_queue = 0u64;
    let result = unsafe {
        create_external(
            device.handle(),
            &queue_info,
            std::ptr::null(),
            &mut external_queue,
        )
    };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkCreateExternalComputeQueueNV: {result:?}"));
    }
    if external_queue == 0 {
        return Err("vkCreateExternalComputeQueueNV returned a null queue".to_owned());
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
        physical,
        surface,
    )?;
    let command_pool = unsafe {
        device
            .create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(queue_family)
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
    let data_size = properties.external_data_size as usize;
    let mut data = vec![0u8; data_size];
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
        pump_messages();
        let mut params = ExternalComputeQueueDataParamsNv {
            s_type: EXTERNAL_COMPUTE_QUEUE_DATA_PARAMS_NV,
            p_next: std::ptr::null(),
            device_index: 0,
        };
        data.fill(0);
        unsafe { get_data(external_queue, &mut params, data.as_mut_ptr().cast()) };
        let (image_index, _) = unsafe {
            swapchain_device.acquire_next_image(
                swapchain,
                u64::MAX,
                acquire_semaphore,
                vk::Fence::null(),
            )
        }
        .map_err(|error| format!("acquire: {error}"))?;
        unsafe { device.reset_command_pool(command_pool, vk::CommandPoolResetFlags::empty()) }
            .map_err(|error| format!("reset command pool: {error}"))?;
        let clear = vk::ClearValue {
            color: vk::ClearColorValue {
                float32: [(frames as f32 * 0.125) % 1.0, 0.25, 0.5, 1.0],
            },
        };
        let pass_begin = vk::RenderPassBeginInfo::default()
            .render_pass(render_pass)
            .framebuffer(framebuffers[image_index as usize])
            .render_area(vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: swapchain_extent,
            })
            .clear_values(std::slice::from_ref(&clear));
        unsafe {
            device
                .begin_command_buffer(
                    command_buffer,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("begin command buffer: {error}"))?;
            device.cmd_begin_render_pass(command_buffer, &pass_begin, vk::SubpassContents::INLINE);
            device.cmd_end_render_pass(command_buffer);
            device
                .end_command_buffer(command_buffer)
                .map_err(|error| format!("end command buffer: {error}"))?;
        }
        let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
        let submit = vk::SubmitInfo::default()
            .wait_semaphores(std::slice::from_ref(&acquire_semaphore))
            .wait_dst_stage_mask(&wait_stages)
            .command_buffers(std::slice::from_ref(&command_buffer))
            .signal_semaphores(std::slice::from_ref(&render_semaphore));
        unsafe { device.queue_submit(queue, &[submit], vk::Fence::null()) }
            .map_err(|error| format!("submit: {error}"))?;
        let present = vk::PresentInfoKHR::default()
            .wait_semaphores(std::slice::from_ref(&render_semaphore))
            .swapchains(std::slice::from_ref(&swapchain))
            .image_indices(std::slice::from_ref(&image_index));
        match unsafe { swapchain_device.queue_present(queue, &present) } {
            Ok(_) | Err(vk::Result::SUBOPTIMAL_KHR) => {}
            Err(error) => return Err(format!("present: {error}")),
        }
        unsafe { device.queue_wait_idle(queue) }.map_err(|error| format!("queue idle: {error}"))?;
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        device.device_wait_idle().ok();
        destroy_external(device.handle(), external_queue, std::ptr::null());
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
