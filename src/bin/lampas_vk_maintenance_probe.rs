#![cfg(target_os = "windows")]

use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const INDEX_BUFFER_SIZE: u64 = 64;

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
            let class_name = wide("lampas-vk-maintenance-probe");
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
            let title = wide("lampas vk maintenance probe");
            let handle = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                WIDTH as i32,
                HEIGHT as i32,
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

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
    maintenance12: bool,
}

fn supports_extension(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    name: &std::ffi::CStr,
) -> bool {
    unsafe { instance.enumerate_device_extension_properties(physical) }
        .map(|extensions| {
            extensions
                .iter()
                .any(|extension| extension.extension_name_as_c_str() == Ok(name))
        })
        .unwrap_or(false)
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    let required = [
        c"VK_KHR_maintenance7",
        c"VK_KHR_maintenance8",
        c"VK_KHR_maintenance9",
        c"VK_KHR_maintenance10",
        c"VK_KHR_maintenance11",
    ];
    for physical in physicals {
        if !required
            .iter()
            .all(|name| supports_extension(instance, physical, name))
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
                return Ok(Found {
                    physical,
                    queue_family: index as u32,
                    maintenance12: supports_extension(instance, physical, c"VK_KHR_maintenance12"),
                });
            }
        }
    }
    Err("maintenance unsupported: no physical device exposes graphics presentation with maintenance7-11".to_owned())
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-maintenance-probe")
        .application_version(1)
        .api_version(vk::API_VERSION_1_3);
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
    let found = find_physical(&instance, &surface_instance, surface)?;
    #[repr(C)]
    struct Feature {
        s_type: i32,
        p_next: *const std::ffi::c_void,
        enabled: u32,
    }
    let priorities = [1.0f32];
    let mut queue_info =
        vk::DeviceQueueCreateInfo::default().queue_family_index(found.queue_family);
    if found.maintenance12 {
        queue_info.queue_count = 1;
        queue_info.p_queue_priorities = std::ptr::null();
    } else {
        queue_info = queue_info.queue_priorities(&priorities);
    }
    let queue_create = [queue_info];
    let mut vulkan13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    let mut feature7 = Feature {
        s_type: 1_000_562_000,
        p_next: std::ptr::null(),
        enabled: 1,
    };
    let mut feature8 = Feature {
        s_type: 1_000_574_000,
        p_next: std::ptr::null(),
        enabled: 1,
    };
    let mut feature9 = Feature {
        s_type: 1_000_584_000,
        p_next: std::ptr::null(),
        enabled: 1,
    };
    let mut feature10 = Feature {
        s_type: 1_000_630_000,
        p_next: std::ptr::null(),
        enabled: 1,
    };
    let mut feature11 = Feature {
        s_type: 1_000_657_000,
        p_next: std::ptr::null(),
        enabled: 1,
    };
    let feature12 = Feature {
        s_type: 1_000_680_000,
        p_next: std::ptr::null(),
        enabled: 1,
    };
    if found.maintenance12 {
        feature11.p_next = (&feature12 as *const Feature).cast();
    }
    feature10.p_next = (&feature11 as *const Feature).cast();
    feature9.p_next = (&feature10 as *const Feature).cast();
    feature8.p_next = (&feature9 as *const Feature).cast();
    feature7.p_next = (&feature8 as *const Feature).cast();
    let mut device_extensions = vec![
        ash::khr::swapchain::NAME.as_ptr(),
        c"VK_KHR_maintenance7".as_ptr(),
        c"VK_KHR_maintenance8".as_ptr(),
        c"VK_KHR_maintenance9".as_ptr(),
        c"VK_KHR_maintenance10".as_ptr(),
        c"VK_KHR_maintenance11".as_ptr(),
    ];
    if found.maintenance12 {
        device_extensions.push(c"VK_KHR_maintenance12".as_ptr());
    }
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions);
    vulkan13.p_next = (&feature7 as *const Feature).cast_mut().cast();
    device_create.p_next = (&vulkan13 as *const vk::PhysicalDeviceVulkan13Features<'_>).cast();
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let formats =
        unsafe { surface_instance.get_physical_device_surface_formats(found.physical, surface) }
            .map_err(|error| format!("surface formats: {error}"))?;
    let format = formats.first().copied().unwrap_or(vk::SurfaceFormatKHR {
        format: vk::Format::B8G8R8A8_UNORM,
        color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
    });
    let surface_capabilities = unsafe {
        surface_instance.get_physical_device_surface_capabilities(found.physical, surface)
    }
    .map_err(|error| format!("surface capabilities: {error}"))?;
    let swapchain_extent = if surface_capabilities.current_extent.width != u32::MAX
        && surface_capabilities.current_extent.height != u32::MAX
    {
        surface_capabilities.current_extent
    } else {
        vk::Extent2D {
            width: WIDTH.clamp(
                surface_capabilities.min_image_extent.width,
                surface_capabilities.max_image_extent.width,
            ),
            height: HEIGHT.clamp(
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
    let mem_properties = unsafe { instance.get_physical_device_memory_properties(found.physical) };
    let find_memory = |requirements: &vk::MemoryRequirements, flags: vk::MemoryPropertyFlags| {
        (0..mem_properties.memory_type_count)
            .find(|index| {
                requirements.memory_type_bits & (1 << index) != 0
                    && mem_properties.memory_types[*index as usize]
                        .property_flags
                        .contains(flags)
            })
            .ok_or_else(|| {
                format!(
                    "maintenance unsupported: no memory type for flags {:#x}",
                    flags.as_raw()
                )
            })
    };
    let index_create = vk::BufferCreateInfo::default()
        .size(INDEX_BUFFER_SIZE)
        .usage(vk::BufferUsageFlags::INDEX_BUFFER | vk::BufferUsageFlags::TRANSFER_DST)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let index_buffer = unsafe { device.create_buffer(&index_create, None) }
        .map_err(|error| format!("index buffer: {error}"))?;
    let index_requirements = unsafe { device.get_buffer_memory_requirements(index_buffer) };
    let index_memory_type =
        find_memory(&index_requirements, vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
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
    #[repr(C)]
    struct MemoryBarrierAccessFlags3 {
        s_type: i32,
        p_next: *const std::ffi::c_void,
        source_access_3: u64,
        destination_access_3: u64,
    }
    let access3 = MemoryBarrierAccessFlags3 {
        s_type: 1_000_574_002,
        p_next: std::ptr::null(),
        source_access_3: 0,
        destination_access_3: 0,
    };
    let query_pool = unsafe {
        device.create_query_pool(
            &vk::QueryPoolCreateInfo::default()
                .flags(vk::QueryPoolCreateFlags::from_raw(1))
                .query_type(vk::QueryType::TIMESTAMP)
                .query_count(128),
            None,
        )
    }
    .map_err(|error| format!("query pool: {error}"))?;
    let create_transfer_buffer = |size: u64| -> Result<(vk::Buffer, vk::DeviceMemory), String> {
        let create = vk::BufferCreateInfo::default()
            .size(size)
            .usage(vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let buffer = unsafe { device.create_buffer(&create, None) }
            .map_err(|error| format!("buffer: {error}"))?;
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        let memory_type = find_memory(&requirements, vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
        let memory = unsafe {
            device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(memory_type),
                None,
            )
        }
        .map_err(|error| format!("buffer memory: {error}"))?;
        unsafe { device.bind_buffer_memory(buffer, memory, 0) }
            .map_err(|error| format!("bind buffer: {error}"))?;
        Ok((buffer, memory))
    };
    let (query_buffer, query_buffer_memory) = create_transfer_buffer(128 * 8)?;
    let (volume_buffer, volume_buffer_memory) = create_transfer_buffer(4 * 4 * 2 * 4)?;
    let volume_info = vk::ImageCreateInfo::default()
        .flags(vk::ImageCreateFlags::from_raw(0x20))
        .image_type(vk::ImageType::TYPE_3D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .extent(vk::Extent3D {
            width: 4,
            height: 4,
            depth: 2,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let volume = unsafe { device.create_image(&volume_info, None) }
        .map_err(|error| format!("volume image: {error}"))?;
    let volume_requirements = unsafe { device.get_image_memory_requirements(volume) };
    let volume_memory_type =
        find_memory(&volume_requirements, vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
    let volume_memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(volume_requirements.size)
                .memory_type_index(volume_memory_type),
            None,
        )
    }
    .map_err(|error| format!("volume memory: {error}"))?;
    unsafe { device.bind_image_memory(volume, volume_memory, 0) }
        .map_err(|error| format!("bind volume: {error}"))?;
    let event_empty = unsafe { device.create_event(&vk::EventCreateInfo::default(), None) }
        .map_err(|error| format!("event: {error}"))?;
    let event_dependency = unsafe { device.create_event(&vk::EventCreateInfo::default(), None) }
        .map_err(|error| format!("event: {error}"))?;
    let _ = (query_buffer_memory, volume_buffer_memory);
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
    let limit = std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let mut frames = 0u32;
    while KEEP_RUNNING.load(Ordering::SeqCst) {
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
            device.cmd_bind_index_buffer(command_buffer, index_buffer, 0, vk::IndexType::UINT16);
            let query = frames % 128;
            device.cmd_write_timestamp(
                command_buffer,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                query_pool,
                query,
            );
            device.cmd_copy_query_pool_results(
                command_buffer,
                query_pool,
                query,
                1,
                query_buffer,
                u64::from(query) * 8,
                8,
                vk::QueryResultFlags::TYPE_64,
            );
            let empty = vk::DependencyInfo::default();
            device.cmd_set_event2(command_buffer, event_empty, &empty);
            let mut memory =
                vk::MemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::TRANSFER);
            memory.p_next = (&access3 as *const MemoryBarrierAccessFlags3).cast();
            let dependency = vk::DependencyInfo::default()
                .dependency_flags(vk::DependencyFlags::from_raw(0x40))
                .memory_barriers(std::slice::from_ref(&memory));
            device.cmd_set_event2(command_buffer, event_dependency, &dependency);
            device.cmd_reset_event(
                command_buffer,
                event_empty,
                vk::PipelineStageFlags::TOP_OF_PIPE,
            );
            device.cmd_reset_event(
                command_buffer,
                event_dependency,
                vk::PipelineStageFlags::TOP_OF_PIPE,
            );
            let slice = |base: u32| vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: base,
                layer_count: 1,
            };
            let both = vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 2,
            };
            let image_barrier = |range: vk::ImageSubresourceRange,
                                 old_layout: vk::ImageLayout,
                                 new_layout: vk::ImageLayout,
                                 extended: bool| {
                let mut barrier = vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                    .dst_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                    .src_access_mask(
                        vk::AccessFlags2::TRANSFER_WRITE | vk::AccessFlags2::TRANSFER_READ,
                    )
                    .dst_access_mask(
                        vk::AccessFlags2::TRANSFER_WRITE | vk::AccessFlags2::TRANSFER_READ,
                    )
                    .old_layout(old_layout)
                    .new_layout(new_layout)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(volume)
                    .subresource_range(range);
                if extended {
                    barrier.p_next = (&access3 as *const MemoryBarrierAccessFlags3).cast();
                }
                let info = vk::DependencyInfo::default()
                    .image_memory_barriers(std::slice::from_ref(&barrier));
                device.cmd_pipeline_barrier2(command_buffer, &info);
            };
            let initial = if frames == 0 {
                vk::ImageLayout::UNDEFINED
            } else {
                vk::ImageLayout::GENERAL
            };
            image_barrier(
                slice(0),
                initial,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                true,
            );
            image_barrier(
                slice(1),
                initial,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                false,
            );
            device.cmd_clear_color_image(
                command_buffer,
                volume,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &vk::ClearColorValue {
                    float32: [0.25, 0.5, 0.75, 1.0],
                },
                &[vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                }],
            );
            image_barrier(
                both,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                vk::ImageLayout::GENERAL,
                false,
            );
            image_barrier(
                slice(1),
                vk::ImageLayout::GENERAL,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                false,
            );
            image_barrier(
                slice(1),
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                vk::ImageLayout::GENERAL,
                false,
            );
            image_barrier(
                both,
                vk::ImageLayout::GENERAL,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                false,
            );
            device.cmd_copy_image_to_buffer(
                command_buffer,
                volume,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                volume_buffer,
                &[vk::BufferImageCopy {
                    buffer_offset: 0,
                    buffer_row_length: 0,
                    buffer_image_height: 0,
                    image_subresource: vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    },
                    image_offset: vk::Offset3D { x: 0, y: 0, z: 0 },
                    image_extent: vk::Extent3D {
                        width: 4,
                        height: 4,
                        depth: 2,
                    },
                }],
            );
            let all_access = vk::AccessFlags2::TRANSFER_WRITE | vk::AccessFlags2::TRANSFER_READ;
            let finish = vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                .dst_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                .src_access_mask(all_access)
                .dst_access_mask(all_access);
            let finish =
                vk::DependencyInfo::default().memory_barriers(std::slice::from_ref(&finish));
            device.cmd_pipeline_barrier2(command_buffer, &finish);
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
