#![cfg(target_os = "windows")]

use std::ffi::CStr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;
use ash::vk::Handle;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_POPUP,
};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const PUSH_BYTES: usize = 24;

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
            let class_name = wide("lampas-vk-access-probe");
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
            let title = wide("lampas vk access probe");
            let handle = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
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

fn read_spirv(directory: &std::path::Path, name: &str) -> Result<Vec<u32>, String> {
    let path = directory.join(name);
    let bytes =
        std::fs::read(&path).map_err(|error| format!("reading {}: {error}", path.display()))?;
    if bytes.len() % 4 != 0 || bytes.is_empty() {
        return Err(format!("{} is not aligned spirv", path.display()));
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect())
}

fn has_extension(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    wanted: &CStr,
) -> Result<bool, String> {
    let properties = unsafe { instance.enumerate_device_extension_properties(physical) }
        .map_err(|error| format!("enumerate device extensions: {error}"))?;
    Ok(properties.iter().any(|property| {
        let name = unsafe { CStr::from_ptr(property.extension_name.as_ptr()) };
        name == wanted
    }))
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
        if !has_extension(instance, physical, ash::khr::swapchain::NAME)? {
            continue;
        }
        let mut features12 = vk::PhysicalDeviceVulkan12Features::default();
        let core_features = {
            let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut features12);
            unsafe { instance.get_physical_device_features2(physical, &mut features) };
            features.features
        };
        if features12.buffer_device_address != vk::TRUE
            || core_features.shader_int64 != vk::TRUE
            || core_features.shader_storage_buffer_array_dynamic_indexing != vk::TRUE
            || core_features.shader_uniform_buffer_array_dynamic_indexing != vk::TRUE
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
            if family
                .queue_flags
                .contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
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
        "access probe unsupported: no physical device exposes buffer device address, shader int64 and descriptor array dynamic indexing with presentation"
            .to_owned(),
    )
}

fn find_memory_type(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    requirements: &vk::MemoryRequirements,
    flags: vk::MemoryPropertyFlags,
) -> Result<u32, String> {
    let properties = unsafe { instance.get_physical_device_memory_properties(physical) };
    (0..properties.memory_type_count)
        .find(|index| {
            requirements.memory_type_bits & (1 << index) != 0
                && properties.memory_types[*index as usize]
                    .property_flags
                    .contains(flags)
        })
        .ok_or_else(|| format!("no memory type for flags {:#x}", flags.as_raw()))
}

struct Buffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
}

fn create_buffer(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    size: u64,
    usage: vk::BufferUsageFlags,
    address: bool,
    contents: &[u8],
) -> Result<Buffer, String> {
    let create = vk::BufferCreateInfo::default()
        .size(size)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = unsafe { device.create_buffer(&create, None) }
        .map_err(|error| format!("create buffer: {error}"))?;
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let memory_type = find_memory_type(
        instance,
        physical,
        &requirements,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let mut flags_info = vk::MemoryAllocateFlagsInfo::default();
    if address {
        flags_info = flags_info.flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
    }
    let mut allocate = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type);
    if address {
        allocate = allocate.push_next(&mut flags_info);
    }
    let memory = unsafe { device.allocate_memory(&allocate, None) }
        .map_err(|error| format!("allocate buffer memory: {error}"))?;
    if let Err(error) = unsafe { device.bind_buffer_memory(buffer, memory, 0) } {
        return Err(format!("bind buffer memory: {error}"));
    }
    let pointer = unsafe {
        device.map_memory(
            memory,
            0,
            requirements.size.max(1),
            vk::MemoryMapFlags::empty(),
        )
    }
    .map_err(|error| format!("map buffer memory: {error}"))?;
    unsafe {
        std::ptr::write_bytes(pointer.cast::<u8>(), 0, requirements.size as usize);
        std::ptr::copy_nonoverlapping(contents.as_ptr(), pointer.cast::<u8>(), contents.len());
        device.unmap_memory(memory);
    }
    Ok(Buffer { buffer, memory })
}

fn create_storage_image(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
) -> Result<(vk::Image, vk::DeviceMemory, vk::ImageView), String> {
    let create = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .extent(vk::Extent3D {
            width: 4,
            height: 4,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(
            vk::ImageUsageFlags::STORAGE
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST,
        )
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let image = unsafe { device.create_image(&create, None) }
        .map_err(|error| format!("create storage image: {error}"))?;
    let requirements = unsafe { device.get_image_memory_requirements(image) };
    let memory_type = find_memory_type(
        instance,
        physical,
        &requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(memory_type),
            None,
        )
    }
    .map_err(|error| format!("allocate image memory: {error}"))?;
    if let Err(error) = unsafe { device.bind_image_memory(image, memory, 0) } {
        return Err(format!("bind image memory: {error}"));
    }
    let view_create = vk::ImageViewCreateInfo::default()
        .image(image)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });
    let view = unsafe { device.create_image_view(&view_create, None) }
        .map_err(|error| format!("create image view: {error}"))?;
    Ok((image, memory, view))
}

fn push_constant(index: u32, read_address: u64, write_address: u64) -> [u8; PUSH_BYTES] {
    let mut bytes = [0u8; PUSH_BYTES];
    bytes[0..4].copy_from_slice(&index.to_le_bytes());
    bytes[4..8].copy_from_slice(&0u32.to_le_bytes());
    bytes[8..16].copy_from_slice(&read_address.to_le_bytes());
    bytes[16..24].copy_from_slice(&write_address.to_le_bytes());
    bytes
}

fn run() -> Result<(), String> {
    let shader_directory = PathBuf::from(
        std::env::var_os("LAMPAS_PROBE_SHADER_DIR")
            .ok_or_else(|| "LAMPAS_PROBE_SHADER_DIR is not set".to_owned())?,
    );
    let shader = read_spirv(&shader_directory, "access_comp.spv")?;
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-access-probe")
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
    let formats =
        unsafe { surface_instance.get_physical_device_surface_formats(found.physical, surface) }
            .map_err(|error| format!("surface formats: {error}"))?;
    let format = formats
        .iter()
        .copied()
        .find(|format| {
            format.format == vk::Format::R8G8B8A8_UNORM
                && format.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
        })
        .ok_or_else(|| {
            "access probe unsupported: surface does not expose R8G8B8A8_UNORM nonlinear".to_owned()
        })?;
    let capabilities = unsafe {
        surface_instance.get_physical_device_surface_capabilities(found.physical, surface)
    }
    .map_err(|error| format!("surface capabilities: {error}"))?;
    let extent = if capabilities.current_extent.width != u32::MAX
        && capabilities.current_extent.height != u32::MAX
    {
        capabilities.current_extent
    } else {
        vk::Extent2D {
            width: WIDTH,
            height: HEIGHT,
        }
    };
    if extent.width != WIDTH || extent.height != HEIGHT {
        return Err(format!(
            "access probe unsupported: surface extent {}x{} is not {WIDTH}x{HEIGHT}",
            extent.width, extent.height
        ));
    }
    let priorities = [1.0f32];
    let queue_create = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities)];
    let features = vk::PhysicalDeviceFeatures::default()
        .shader_int64(true)
        .shader_storage_buffer_array_dynamic_indexing(true)
        .shader_uniform_buffer_array_dynamic_indexing(true);
    let mut features12 = vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true);
    let mut maintenance5 = vk::PhysicalDeviceMaintenance5FeaturesKHR::default();
    let enable_maintenance5 =
        if has_extension(&instance, found.physical, ash::khr::maintenance5::NAME)? {
            let mut supported12 = vk::PhysicalDeviceVulkan12Features::default();
            let mut query = vk::PhysicalDeviceFeatures2::default()
                .push_next(&mut supported12)
                .push_next(&mut maintenance5);
            unsafe { instance.get_physical_device_features2(found.physical, &mut query) };
            maintenance5.p_next = std::ptr::null_mut();
            maintenance5.maintenance5 == vk::TRUE
        } else {
            false
        };
    if enable_maintenance5 {
        maintenance5.maintenance5 = vk::TRUE;
    }
    let mut features2 = vk::PhysicalDeviceFeatures2::default()
        .features(features)
        .push_next(&mut features12);
    if enable_maintenance5 {
        features2 = features2.push_next(&mut maintenance5);
    }
    let mut device_extensions = vec![ash::khr::swapchain::NAME.as_ptr()];
    if enable_maintenance5 {
        device_extensions.push(ash::khr::maintenance5::NAME.as_ptr());
    }
    let device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions)
        .push_next(&mut features2);
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);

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
        .clipped(true);
    let swapchain = unsafe { swapchain_device.create_swapchain(&swapchain_create, None) }
        .map_err(|error| format!("vkCreateSwapchainKHR: {error}"))?;
    let swapchain_images = unsafe { swapchain_device.get_swapchain_images(swapchain) }
        .map_err(|error| format!("swapchain images: {error}"))?;
    let mut views = Vec::new();
    for image in &swapchain_images {
        let create = vk::ImageViewCreateInfo::default()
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
            unsafe { device.create_image_view(&create, None) }
                .map_err(|error| format!("image view: {error}"))?,
        );
    }
    let color_attachment = vk::AttachmentDescription::default()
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
    let render_pass_create = vk::RenderPassCreateInfo::default()
        .attachments(std::slice::from_ref(&color_attachment))
        .subpasses(std::slice::from_ref(&subpass));
    let render_pass = unsafe { device.create_render_pass(&render_pass_create, None) }
        .map_err(|error| format!("render pass: {error}"))?;
    let mut framebuffers = Vec::new();
    for view in &views {
        let framebuffer_create = vk::FramebufferCreateInfo::default()
            .render_pass(render_pass)
            .attachments(std::slice::from_ref(view))
            .width(extent.width)
            .height(extent.height)
            .layers(1);
        framebuffers.push(
            unsafe { device.create_framebuffer(&framebuffer_create, None) }
                .map_err(|error| format!("framebuffer: {error}"))?,
        );
    }

    let buffer_usage = vk::BufferUsageFlags::STORAGE_BUFFER
        | vk::BufferUsageFlags::UNIFORM_BUFFER
        | vk::BufferUsageFlags::TRANSFER_SRC
        | vk::BufferUsageFlags::TRANSFER_DST
        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
    let mut values = [10u32, 20, 0];
    let mut ssbos = Vec::new();
    for value in &mut values {
        let bytes = value.to_le_bytes();
        ssbos.push(create_buffer(
            &instance,
            found.physical,
            &device,
            16,
            buffer_usage,
            true,
            &bytes,
        )?);
    }
    let factors = [3u32, 5];
    let mut ubos = Vec::new();
    for factor in factors {
        let bytes = factor.to_le_bytes();
        ubos.push(create_buffer(
            &instance,
            found.physical,
            &device,
            16,
            vk::BufferUsageFlags::UNIFORM_BUFFER
                | vk::BufferUsageFlags::TRANSFER_SRC
                | vk::BufferUsageFlags::TRANSFER_DST,
            false,
            &bytes,
        )?);
    }
    let read_bytes = 7u32.to_le_bytes();
    let bda_read = create_buffer(
        &instance,
        found.physical,
        &device,
        32,
        buffer_usage,
        true,
        &read_bytes,
    )?;
    let write_bytes = 0u32.to_le_bytes();
    let bda_write = create_buffer(
        &instance,
        found.physical,
        &device,
        32,
        buffer_usage,
        true,
        &write_bytes,
    )?;
    let read_address = unsafe {
        device.get_buffer_device_address(
            &vk::BufferDeviceAddressInfo::default().buffer(bda_read.buffer),
        )
    };
    let write_address = unsafe {
        device.get_buffer_device_address(
            &vk::BufferDeviceAddressInfo::default().buffer(bda_write.buffer),
        )
    };
    let (image0, image0_memory, image0_view) =
        create_storage_image(&instance, found.physical, &device)?;
    let (image1, image1_memory, image1_view) =
        create_storage_image(&instance, found.physical, &device)?;
    let maintenance5_buffer = if enable_maintenance5 {
        let usage2 = vk::BufferUsageFlags2KHR::from_raw(
            vk::BufferUsageFlags::UNIFORM_TEXEL_BUFFER.as_raw() as u64,
        );
        let mut create = vk::BufferCreateInfo::default()
            .size(16)
            .usage(vk::BufferUsageFlags::empty())
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let usage_info = vk::BufferUsageFlags2CreateInfoKHR::default().usage(usage2);
        create.p_next = (&usage_info as *const vk::BufferUsageFlags2CreateInfoKHR<'_>).cast();
        let buffer = unsafe { device.create_buffer(&create, None) }
            .map_err(|error| format!("create usage2 buffer: {error}"))?;
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        let memory_type = find_memory_type(
            &instance,
            found.physical,
            &requirements,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        let memory = unsafe {
            device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(memory_type),
                None,
            )
        }
        .map_err(|error| format!("allocate usage2 buffer memory: {error}"))?;
        unsafe { device.bind_buffer_memory(buffer, memory, 0) }
            .map_err(|error| format!("bind usage2 buffer memory: {error}"))?;
        let mut view_create = vk::BufferViewCreateInfo::default()
            .buffer(buffer)
            .format(vk::Format::R32_UINT)
            .offset(0)
            .range(16);
        let view_usage = vk::BufferUsageFlags2CreateInfoKHR::default().usage(usage2);
        view_create.p_next = (&view_usage as *const vk::BufferUsageFlags2CreateInfoKHR<'_>).cast();
        let view = unsafe { device.create_buffer_view(&view_create, None) }
            .map_err(|error| format!("create usage2 buffer view: {error}"))?;
        Some((Buffer { buffer, memory }, view))
    } else {
        None
    };

    let set_layout_bindings = [
        vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .descriptor_count(3)
            .stage_flags(vk::ShaderStageFlags::COMPUTE),
        vk::DescriptorSetLayoutBinding::default()
            .binding(1)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
            .descriptor_count(2)
            .stage_flags(vk::ShaderStageFlags::COMPUTE),
        vk::DescriptorSetLayoutBinding::default()
            .binding(2)
            .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
            .descriptor_count(2)
            .stage_flags(vk::ShaderStageFlags::COMPUTE),
    ];
    let set_layout = unsafe {
        device.create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default().bindings(&set_layout_bindings),
            None,
        )
    }
    .map_err(|error| format!("descriptor set layout: {error}"))?;
    let pool_sizes = [
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::STORAGE_BUFFER,
            descriptor_count: 3,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::UNIFORM_BUFFER,
            descriptor_count: 2,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::STORAGE_IMAGE,
            descriptor_count: 2,
        },
    ];
    let pool = unsafe {
        device.create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo::default()
                .max_sets(1)
                .pool_sizes(&pool_sizes),
            None,
        )
    }
    .map_err(|error| format!("descriptor pool: {error}"))?;
    let set_layouts = [set_layout];
    let descriptor_set = unsafe {
        device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(pool)
                .set_layouts(&set_layouts),
        )
    }
    .map_err(|error| format!("descriptor set: {error}"))?[0];
    let store_info: Vec<vk::DescriptorBufferInfo> = ssbos
        .iter()
        .map(|buffer| {
            vk::DescriptorBufferInfo::default()
                .buffer(buffer.buffer)
                .offset(0)
                .range(vk::WHOLE_SIZE)
        })
        .collect();
    let uniform_info: Vec<vk::DescriptorBufferInfo> = ubos
        .iter()
        .map(|buffer| {
            vk::DescriptorBufferInfo::default()
                .buffer(buffer.buffer)
                .offset(0)
                .range(vk::WHOLE_SIZE)
        })
        .collect();
    let image_infos = [
        vk::DescriptorImageInfo::default()
            .image_view(image0_view)
            .image_layout(vk::ImageLayout::GENERAL),
        vk::DescriptorImageInfo::default()
            .image_view(image1_view)
            .image_layout(vk::ImageLayout::GENERAL),
    ];
    let writes = [
        vk::WriteDescriptorSet::default()
            .dst_set(descriptor_set)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .buffer_info(&store_info),
        vk::WriteDescriptorSet::default()
            .dst_set(descriptor_set)
            .dst_binding(1)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
            .buffer_info(&uniform_info),
        vk::WriteDescriptorSet::default()
            .dst_set(descriptor_set)
            .dst_binding(2)
            .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
            .image_info(&image_infos),
    ];
    unsafe { device.update_descriptor_sets(&writes, &[]) };

    let push_range = vk::PushConstantRange::default()
        .stage_flags(vk::ShaderStageFlags::COMPUTE)
        .offset(0)
        .size(PUSH_BYTES as u32);
    let pipeline_layout = unsafe {
        device.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo::default()
                .set_layouts(&set_layouts)
                .push_constant_ranges(std::slice::from_ref(&push_range)),
            None,
        )
    }
    .map_err(|error| format!("pipeline layout: {error}"))?;
    let module = if enable_maintenance5 {
        vk::ShaderModule::null()
    } else {
        unsafe {
            device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&shader), None)
        }
        .map_err(|error| format!("compute shader module: {error}"))?
    };
    let inline_module = vk::ShaderModuleCreateInfo::default().code(&shader);
    let mut stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(module)
        .name(c"main");
    if enable_maintenance5 {
        stage.p_next = (&inline_module as *const vk::ShaderModuleCreateInfo<'_>).cast();
    }
    let pipeline = unsafe {
        device.create_compute_pipelines(
            vk::PipelineCache::null(),
            std::slice::from_ref(
                &vk::ComputePipelineCreateInfo::default()
                    .stage(stage)
                    .layout(pipeline_layout),
            ),
            None,
        )
    }
    .map_err(|(_, error)| format!("compute pipeline: {error}"))?[0];
    if !module.is_null() {
        unsafe { device.destroy_shader_module(module, None) };
    }

    let pool_create = vk::CommandPoolCreateInfo::default()
        .queue_family_index(found.queue_family)
        .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
    let command_pool = unsafe { device.create_command_pool(&pool_create, None) }
        .map_err(|error| format!("command pool: {error}"))?;
    let command = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("command buffers: {error}"))?[0];
    let acquire = unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
        .map_err(|error| format!("acquire semaphore: {error}"))?;
    let rendered = unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
        .map_err(|error| format!("render semaphore: {error}"))?;
    let limit = std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let mut frames = 0u32;
    while KEEP_RUNNING.load(Ordering::SeqCst) {
        pump_messages();
        let (image_index, _) = unsafe {
            swapchain_device.acquire_next_image(swapchain, u64::MAX, acquire, vk::Fence::null())
        }
        .map_err(|error| format!("acquire: {error}"))?;
        unsafe {
            device
                .reset_command_pool(command_pool, vk::CommandPoolResetFlags::empty())
                .map_err(|error| format!("reset pool: {error}"))?;
            device
                .begin_command_buffer(
                    command,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("begin command: {error}"))?;
            let image_barriers = [
                vk::ImageMemoryBarrier::default()
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .new_layout(vk::ImageLayout::GENERAL)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(image0)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    })
                    .src_access_mask(vk::AccessFlags::empty())
                    .dst_access_mask(vk::AccessFlags::SHADER_WRITE | vk::AccessFlags::SHADER_READ),
                vk::ImageMemoryBarrier::default()
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .new_layout(vk::ImageLayout::GENERAL)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(image1)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    })
                    .src_access_mask(vk::AccessFlags::empty())
                    .dst_access_mask(vk::AccessFlags::SHADER_WRITE | vk::AccessFlags::SHADER_READ),
            ];
            device.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &image_barriers,
            );
            device.cmd_bind_pipeline(command, vk::PipelineBindPoint::COMPUTE, pipeline);
            device.cmd_bind_descriptor_sets(
                command,
                vk::PipelineBindPoint::COMPUTE,
                pipeline_layout,
                0,
                &[descriptor_set],
                &[],
            );
            for index in 0..2u32 {
                let bytes = push_constant(index, read_address, write_address);
                device.cmd_push_constants(
                    command,
                    pipeline_layout,
                    vk::ShaderStageFlags::COMPUTE,
                    0,
                    &bytes,
                );
                device.cmd_dispatch(command, 1, 1, 1);
            }
            let clear = vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.1, 0.2, 0.3, 1.0],
                },
            };
            let begin = vk::RenderPassBeginInfo::default()
                .render_pass(render_pass)
                .framebuffer(framebuffers[image_index as usize])
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent,
                })
                .clear_values(std::slice::from_ref(&clear));
            device.cmd_begin_render_pass(command, &begin, vk::SubpassContents::INLINE);
            device.cmd_end_render_pass(command);
            device
                .end_command_buffer(command)
                .map_err(|error| format!("end command: {error}"))?;
            let wait = [acquire];
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
                | vk::PipelineStageFlags::COMPUTE_SHADER];
            let signal = [rendered];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(&wait)
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(std::slice::from_ref(&command))
                .signal_semaphores(&signal);
            device
                .queue_submit(queue, &[submit], vk::Fence::null())
                .map_err(|error| format!("queue submit: {error}"))?;
            let present = vk::PresentInfoKHR::default()
                .wait_semaphores(&signal)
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
        device.destroy_semaphore(acquire, None);
        device.destroy_semaphore(rendered, None);
        device.destroy_command_pool(command_pool, None);
        device.destroy_pipeline(pipeline, None);
        device.destroy_pipeline_layout(pipeline_layout, None);
        if let Some((buffer, view)) = maintenance5_buffer {
            device.destroy_buffer_view(view, None);
            device.destroy_buffer(buffer.buffer, None);
            device.free_memory(buffer.memory, None);
        }
        device.destroy_descriptor_pool(pool, None);
        device.destroy_descriptor_set_layout(set_layout, None);
        device.destroy_image_view(image1_view, None);
        device.destroy_image(image1, None);
        device.free_memory(image1_memory, None);
        device.destroy_image_view(image0_view, None);
        device.destroy_image(image0, None);
        device.free_memory(image0_memory, None);
        for buffer in ssbos
            .iter()
            .chain(ubos.iter())
            .chain([&bda_read, &bda_write])
        {
            device.destroy_buffer(buffer.buffer, None);
            device.free_memory(buffer.memory, None);
        }
        for framebuffer in framebuffers {
            device.destroy_framebuffer(framebuffer, None);
        }
        device.destroy_render_pass(render_pass, None);
        for view in views {
            device.destroy_image_view(view, None);
        }
        swapchain_device.destroy_swapchain(swapchain, None);
        device.destroy_device(None);
        surface_instance.destroy_surface(surface, None);
        instance.destroy_instance(None);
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
