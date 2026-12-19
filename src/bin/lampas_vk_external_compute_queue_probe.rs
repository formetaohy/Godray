#![cfg(target_os = "windows")]

use std::ffi::{CStr, CString, c_void};
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk::{self, Handle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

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

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_CLOSE => {
                DestroyWindow(window);
                0
            }
            WM_DESTROY => {
                KEEP_RUNNING.store(false, Ordering::SeqCst);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

struct Window {
    handle: HWND,
}

impl Window {
    fn create() -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class_name = wide("lampas-vk-external-compute-queue-probe");
            let class = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(window_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance as _,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                return Err("RegisterClassW failed".to_owned());
            }
            let title = wide("lampas vk external compute queue probe");
            let handle = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                64,
                64,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance as _,
                std::ptr::null(),
            );
            if handle.is_null() {
                return Err("CreateWindowExW failed".to_owned());
            }
            let mode = match std::env::var_os("LAMPAS_PROBE_SHOW") {
                Some(_) => SW_SHOWMINNOACTIVE,
                None => SW_HIDE,
            };
            ShowWindow(handle, mode);
            Ok(Self { handle })
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.handle);
        }
    }
}

fn pump_messages() {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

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
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-external-compute-queue-probe")
        .application_version(1)
        .api_version(vk::API_VERSION_1_2);
    let instance_extensions = [
        ash::khr::surface::NAME.as_ptr(),
        ash::khr::win32_surface::NAME.as_ptr(),
    ];
    let instance_create = vk::InstanceCreateInfo::default()
        .application_info(&application)
        .enabled_extension_names(&instance_extensions);
    let instance = unsafe { entry.create_instance(&instance_create, None) }
        .map_err(|error| format!("vkCreateInstance: {error}"))?;
    let surface_instance = ash::khr::surface::Instance::new(&entry, &instance);
    let win32 = ash::khr::win32_surface::Instance::new(&entry, &instance);
    let surface_create = vk::Win32SurfaceCreateInfoKHR::default()
        .hinstance(unsafe { GetModuleHandleW(std::ptr::null()) } as _)
        .hwnd(window.handle as _);
    let surface = unsafe { win32.create_win32_surface(&surface_create, None) }
        .map_err(|error| format!("vkCreateWin32SurfaceKHR: {error}"))?;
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
    let priorities = [1.0f32];
    let queue_create = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(queue_family)
        .queue_priorities(&priorities)];
    let mut external_create = ExternalComputeQueueDeviceCreateInfoNv {
        s_type: EXTERNAL_COMPUTE_QUEUE_DEVICE_CREATE_INFO_NV,
        p_next: std::ptr::null(),
        reserved_external_queues: 1,
    };
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&extension_pointers);
    device_create.p_next =
        (&mut external_create as *mut ExternalComputeQueueDeviceCreateInfoNv).cast();
    let device = unsafe { instance.create_device(physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(queue_family, 0) };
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
    let formats =
        unsafe { surface_instance.get_physical_device_surface_formats(physical, surface) }
            .map_err(|error| format!("surface formats: {error}"))?;
    let format = formats.first().copied().unwrap_or(vk::SurfaceFormatKHR {
        format: vk::Format::B8G8R8A8_UNORM,
        color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
    });
    let surface_capabilities =
        unsafe { surface_instance.get_physical_device_surface_capabilities(physical, surface) }
            .map_err(|error| format!("surface capabilities: {error}"))?;
    let swapchain_extent = if surface_capabilities.current_extent.width != u32::MAX
        && surface_capabilities.current_extent.height != u32::MAX
    {
        surface_capabilities.current_extent
    } else {
        vk::Extent2D {
            width: 64u32.clamp(
                surface_capabilities.min_image_extent.width,
                surface_capabilities.max_image_extent.width,
            ),
            height: 64u32.clamp(
                surface_capabilities.min_image_extent.height,
                surface_capabilities.max_image_extent.height,
            ),
        }
    };
    let swapchain_create = vk::SwapchainCreateInfoKHR::default()
        .surface(surface)
        .min_image_count(2)
        .image_format(format.format)
        .image_color_space(format.color_space)
        .image_extent(swapchain_extent)
        .image_array_layers(1)
        .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
        .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
        .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
        .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
        .present_mode(vk::PresentModeKHR::FIFO)
        .clipped(true);
    let swapchain = unsafe { swapchain_device.create_swapchain(&swapchain_create, None) }
        .map_err(|error| format!("vkCreateSwapchainKHR: {error}"))?;
    let swapchain_images = unsafe { swapchain_device.get_swapchain_images(swapchain) }
        .map_err(|error| format!("swapchain images: {error}"))?;
    let mut views = Vec::new();
    for image in &swapchain_images {
        let view_create = vk::ImageViewCreateInfo::default()
            .image(*image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(format.format)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            });
        views.push(
            unsafe { device.create_image_view(&view_create, None) }
                .map_err(|error| format!("image view: {error}"))?,
        );
    }
    let attachment = vk::AttachmentDescription::default()
        .format(format.format)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::STORE)
        .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
        .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .final_layout(vk::ImageLayout::PRESENT_SRC_KHR);
    let color_reference = vk::AttachmentReference::default()
        .attachment(0)
        .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
    let subpass = vk::SubpassDescription::default()
        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
        .color_attachments(std::slice::from_ref(&color_reference));
    let dependency = vk::SubpassDependency::default()
        .src_subpass(vk::SUBPASS_EXTERNAL)
        .dst_subpass(0)
        .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
        .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
        .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE);
    let render_pass_create = vk::RenderPassCreateInfo::default()
        .attachments(std::slice::from_ref(&attachment))
        .subpasses(std::slice::from_ref(&subpass))
        .dependencies(std::slice::from_ref(&dependency));
    let render_pass = unsafe { device.create_render_pass(&render_pass_create, None) }
        .map_err(|error| format!("render pass: {error}"))?;
    let mut framebuffers = Vec::new();
    for view in &views {
        let framebuffer_create = vk::FramebufferCreateInfo::default()
            .render_pass(render_pass)
            .attachments(std::slice::from_ref(view))
            .width(swapchain_extent.width)
            .height(swapchain_extent.height)
            .layers(1);
        framebuffers.push(
            unsafe { device.create_framebuffer(&framebuffer_create, None) }
                .map_err(|error| format!("framebuffer: {error}"))?,
        );
    }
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
    let limit = std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let mut frames = 0u32;
    while KEEP_RUNNING.load(Ordering::SeqCst) {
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

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("probe error: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}
