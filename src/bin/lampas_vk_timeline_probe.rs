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

const WIDTH: u32 = 1024;
const HEIGHT: u32 = 1024;
const REGION: u32 = 512;
const REGION_BYTES: u64 = (REGION as u64) * (REGION as u64) * 4;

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
            let class_name = wide("lampas-vk-timeline-probe");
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
            let title = wide("lampas vk timeline probe");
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
            if family.queue_count >= 2
                && family
                    .queue_flags
                    .contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::TRANSFER)
                && present
            {
                return Ok(Found {
                    physical,
                    queue_family: index as u32,
                });
            }
        }
    }
    Err(
        "timeline unsupported: no physical device has one present queue family with two queues"
            .to_owned(),
    )
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-timeline-probe")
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
    let found = find_physical(&instance, &surface_instance, surface)?;
    let priorities = [1.0f32, 1.0f32];
    let queue_create = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities)];
    let mut timeline_features =
        vk::PhysicalDeviceTimelineSemaphoreFeatures::default().timeline_semaphore(true);
    let device_extensions = [ash::khr::swapchain::NAME.as_ptr()];
    let device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions)
        .push_next(&mut timeline_features);
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue0 = unsafe { device.get_device_queue(found.queue_family, 0) };
    let queue1 = unsafe { device.get_device_queue(found.queue_family, 1) };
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
    let mem_properties = unsafe { instance.get_physical_device_memory_properties(found.physical) };
    let find_memory = |requirements: &vk::MemoryRequirements, flags: vk::MemoryPropertyFlags| {
        (0..mem_properties.memory_type_count)
            .find(|index| {
                requirements.memory_type_bits & (1 << index) != 0
                    && mem_properties.memory_types[*index as usize]
                        .property_flags
                        .contains(flags)
            })
            .ok_or_else(|| format!("no memory type for flags {:#x}", flags.as_raw()))
    };
    let image_create = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .extent(vk::Extent3D {
            width: WIDTH,
            height: HEIGHT,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let image = unsafe { device.create_image(&image_create, None) }
        .map_err(|error| format!("timeline image: {error}"))?;
    let image_memory_requirements = unsafe { device.get_image_memory_requirements(image) };
    let image_memory_type = find_memory(
        &image_memory_requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let image_memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(image_memory_requirements.size)
                .memory_type_index(image_memory_type),
            None,
        )
    }
    .map_err(|error| format!("timeline image memory: {error}"))?;
    unsafe { device.bind_image_memory(image, image_memory, 0) }
        .map_err(|error| format!("bind timeline image: {error}"))?;
    let staging_size = REGION_BYTES * 4;
    let staging_create = vk::BufferCreateInfo::default()
        .size(staging_size)
        .usage(vk::BufferUsageFlags::TRANSFER_SRC)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let staging = unsafe { device.create_buffer(&staging_create, None) }
        .map_err(|error| format!("timeline staging: {error}"))?;
    let staging_requirements = unsafe { device.get_buffer_memory_requirements(staging) };
    let staging_memory_type = find_memory(
        &staging_requirements,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let staging_memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(staging_requirements.size)
                .memory_type_index(staging_memory_type),
            None,
        )
    }
    .map_err(|error| format!("timeline staging memory: {error}"))?;
    unsafe { device.bind_buffer_memory(staging, staging_memory, 0) }
        .map_err(|error| format!("bind timeline staging: {error}"))?;
    let staging_pointer = unsafe {
        device
            .map_memory(staging_memory, 0, staging_size, vk::MemoryMapFlags::empty())
            .map_err(|error| format!("map timeline staging: {error}"))?
    };
    unsafe {
        for region in 0..4u32 {
            let base = staging_pointer
                .cast::<u8>()
                .add((region as usize) * REGION_BYTES as usize);
            for y in 0..REGION {
                for x in 0..REGION {
                    let index = ((y * REGION + x) * 4) as usize;
                    *base.add(index) = (region * 60 + x) as u8;
                    *base.add(index + 1) = (region * 40 + y) as u8;
                    *base.add(index + 2) = (region * 20 + 7) as u8;
                    *base.add(index + 3) = 255;
                }
            }
        }
        device.unmap_memory(staging_memory);
    }
    let subresource = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let pool0 = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(found.queue_family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
            None,
        )
    }
    .map_err(|error| format!("pool0: {error}"))?;
    let pool1 = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(found.queue_family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
            None,
        )
    }
    .map_err(|error| format!("pool1: {error}"))?;
    let pool0_buffers = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(pool0)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(2),
        )
    }
    .map_err(|error| format!("pool0 buffers: {error}"))?;
    let pool1_buffers = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(pool1)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("pool1 buffers: {error}"))?;
    let copy_region = |command_buffer: vk::CommandBuffer, offset: u64, x: i32, y: i32| {
        let region = vk::BufferImageCopy::default()
            .buffer_offset(offset)
            .buffer_row_length(REGION)
            .buffer_image_height(REGION)
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .mip_level(0)
                    .base_array_layer(0)
                    .layer_count(1),
            )
            .image_offset(vk::Offset3D { x, y, z: 0 })
            .image_extent(vk::Extent3D {
                width: REGION,
                height: REGION,
                depth: 1,
            });
        unsafe {
            device.cmd_copy_buffer_to_image(
                command_buffer,
                staging,
                image,
                vk::ImageLayout::GENERAL,
                std::slice::from_ref(&region),
            )
        };
    };
    let setup = pool0_buffers[0];
    unsafe {
        device
            .begin_command_buffer(
                setup,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .map_err(|error| format!("begin setup: {error}"))?;
        let to_general = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::GENERAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(subresource)
            .src_access_mask(vk::AccessFlags::empty())
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
        device.cmd_pipeline_barrier(
            setup,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            std::slice::from_ref(&to_general),
        );
        copy_region(setup, REGION_BYTES * 3, REGION as i32, REGION as i32);
        let memory_barrier = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE);
        device.cmd_pipeline_barrier(
            setup,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            std::slice::from_ref(&memory_barrier),
            &[],
            &[],
        );
        device
            .end_command_buffer(setup)
            .map_err(|error| format!("end setup: {error}"))?;
    }
    let fence = unsafe { device.create_fence(&vk::FenceCreateInfo::default(), None) }
        .map_err(|error| format!("fence: {error}"))?;
    unsafe {
        device
            .queue_submit(
                queue0,
                &[vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&setup))],
                fence,
            )
            .map_err(|error| format!("setup submit: {error}"))?;
        device
            .wait_for_fences(&[fence], true, u64::MAX)
            .map_err(|error| format!("setup wait: {error}"))?;
        device
            .reset_fences(&[fence])
            .map_err(|error| format!("reset setup: {error}"))?;
    }
    let mut timeline_type = vk::SemaphoreTypeCreateInfo::default()
        .semaphore_type(vk::SemaphoreType::TIMELINE)
        .initial_value(0);
    let timeline_create = vk::SemaphoreCreateInfo::default().push_next(&mut timeline_type);
    let timeline = unsafe { device.create_semaphore(&timeline_create, None) }
        .map_err(|error| format!("timeline semaphore: {error}"))?;
    let acquire_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("acquire semaphore: {error}"))?;
    let render_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("render semaphore: {error}"))?;
    let region_done = unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
        .map_err(|error| format!("region semaphore: {error}"))?;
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
                .reset_command_pool(pool0, vk::CommandPoolResetFlags::empty())
                .map_err(|error| format!("reset pool0: {error}"))?;
            device
                .reset_command_pool(pool1, vk::CommandPoolResetFlags::empty())
                .map_err(|error| format!("reset pool1: {error}"))?;
        }
        let buffer_a = pool0_buffers[0];
        let buffer_b = pool1_buffers[0];
        let buffer_c = pool0_buffers[1];
        let base = 3 * u64::from(frames) + 1;
        let value0 = base;
        let value1 = base + 1;
        let previous_wait = if frames == 0 { 0 } else { base - 2 };
        let color = [(frames as f32 * 0.125) % 1.0, 0.25, 0.5, 1.0];
        unsafe {
            device
                .begin_command_buffer(
                    buffer_a,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("begin A: {error}"))?;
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
            device.cmd_begin_render_pass(buffer_a, &pass_begin, vk::SubpassContents::INLINE);
            device.cmd_end_render_pass(buffer_a);
            copy_region(buffer_a, 0, 0, 0);
            device
                .end_command_buffer(buffer_a)
                .map_err(|error| format!("end A: {error}"))?;
            device
                .begin_command_buffer(
                    buffer_b,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("begin B: {error}"))?;
            copy_region(buffer_b, REGION_BYTES, REGION as i32, 0);
            device
                .end_command_buffer(buffer_b)
                .map_err(|error| format!("end B: {error}"))?;
            device
                .begin_command_buffer(
                    buffer_c,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("begin C: {error}"))?;
            copy_region(buffer_c, REGION_BYTES * 2, 0, REGION as i32);
            device
                .end_command_buffer(buffer_c)
                .map_err(|error| format!("end C: {error}"))?;
        }
        unsafe {
            let wait_semaphores_a = [acquire_semaphore, timeline];
            let wait_values_a = [0u64, previous_wait];
            let wait_stages_a = [
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::TRANSFER,
            ];
            let signal_values_a = [value0];
            let mut timeline_a = vk::TimelineSemaphoreSubmitInfo::default()
                .wait_semaphore_values(&wait_values_a)
                .signal_semaphore_values(&signal_values_a);
            let submit_a = vk::SubmitInfo::default()
                .wait_semaphores(&wait_semaphores_a)
                .wait_dst_stage_mask(&wait_stages_a)
                .command_buffers(std::slice::from_ref(&buffer_a))
                .signal_semaphores(std::slice::from_ref(&timeline))
                .push_next(&mut timeline_a);
            device
                .queue_submit(queue0, &[submit_a], vk::Fence::null())
                .map_err(|error| format!("submit A: {error}"))?;

            let wait_values_b = [value0];
            let signal_semaphores_b = [timeline, region_done];
            let signal_values_b = [value1, 0];
            let mut timeline_b = vk::TimelineSemaphoreSubmitInfo::default()
                .wait_semaphore_values(&wait_values_b)
                .signal_semaphore_values(&signal_values_b);
            let submit_b = vk::SubmitInfo::default()
                .wait_semaphores(std::slice::from_ref(&timeline))
                .wait_dst_stage_mask(&[vk::PipelineStageFlags::TRANSFER])
                .command_buffers(std::slice::from_ref(&buffer_b))
                .signal_semaphores(&signal_semaphores_b)
                .push_next(&mut timeline_b);
            device
                .queue_submit(queue1, &[submit_b], vk::Fence::null())
                .map_err(|error| format!("submit B: {error}"))?;

            let wait_values_c = [value0];
            let mut timeline_c =
                vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&wait_values_c);
            let submit_c = vk::SubmitInfo::default()
                .wait_semaphores(std::slice::from_ref(&timeline))
                .wait_dst_stage_mask(&[vk::PipelineStageFlags::TRANSFER])
                .command_buffers(std::slice::from_ref(&buffer_c))
                .push_next(&mut timeline_c);
            device
                .queue_submit(queue0, &[submit_c], vk::Fence::null())
                .map_err(|error| format!("submit C: {error}"))?;

            let submit_d = vk::SubmitInfo::default()
                .wait_semaphores(std::slice::from_ref(&region_done))
                .wait_dst_stage_mask(&[vk::PipelineStageFlags::ALL_COMMANDS])
                .signal_semaphores(std::slice::from_ref(&render_semaphore));
            device
                .queue_submit(queue0, &[submit_d], vk::Fence::null())
                .map_err(|error| format!("submit D: {error}"))?;

            let present = vk::PresentInfoKHR::default()
                .wait_semaphores(std::slice::from_ref(&render_semaphore))
                .swapchains(std::slice::from_ref(&swapchain))
                .image_indices(std::slice::from_ref(&image_index));
            match swapchain_device.queue_present(queue0, &present) {
                Ok(_) | Err(vk::Result::SUBOPTIMAL_KHR) => {}
                Err(error) => return Err(format!("present: {error}")),
            }
            device
                .queue_wait_idle(queue0)
                .map_err(|error| format!("queue0 idle: {error}"))?;
            device
                .queue_wait_idle(queue1)
                .map_err(|error| format!("queue1 idle: {error}"))?;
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

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("probe error: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}
