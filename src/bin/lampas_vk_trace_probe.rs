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
            let class_name = wide("lampas-vk-trace-probe");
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
            let title = wide("lampas vk trace probe");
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
    Err("trace unsupported: no physical device exposes graphics presentation".to_owned())
}

#[repr(C)]
struct FeatureBlock<const N: usize> {
    s_type: i32,
    p_next: *mut std::ffi::c_void,
    flags: [u32; N],
}

impl<const N: usize> FeatureBlock<N> {
    fn link(&mut self, tail: *mut std::ffi::c_void) -> *mut std::ffi::c_void {
        self.p_next = tail;
        (self as *mut Self).cast()
    }
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-trace-probe")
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
    let priorities = [1.0f32];
    let queue_create = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities)];
    let properties = unsafe { instance.enumerate_device_extension_properties(found.physical) }
        .map_err(|error| format!("device extensions: {error}"))?;
    let has_extension = |name: &std::ffi::CStr| {
        properties
            .iter()
            .any(|property| property.extension_name_as_c_str() == Ok(name))
    };
    let split_barrier_available = has_extension(c"VK_EXT_shader_split_barrier");
    let constant_data_available = has_extension(c"VK_KHR_shader_constant_data");
    let device_fault_available = has_extension(c"VK_KHR_device_fault");
    let shader_abort_available =
        has_extension(c"VK_KHR_shader_abort") && device_fault_available && constant_data_available;
    let bfloat16_available = has_extension(c"VK_KHR_shader_bfloat16");
    let float8_available = has_extension(c"VK_EXT_shader_float8");
    let ocp_available = has_extension(c"VK_EXT_shader_ocp_microscaling_types");
    let replicated_available = has_extension(c"VK_EXT_shader_replicated_composites");
    let fma_available = has_extension(c"VK_KHR_shader_fma");
    let index64_available = has_extension(c"VK_EXT_shader_64bit_indexing");
    let raw_access_available = has_extension(c"VK_NV_raw_access_chains");
    let cooperative_matrix_available = has_extension(c"VK_KHR_cooperative_matrix");
    let cooperative_maintenance_available =
        has_extension(c"VK_EXT_cooperative_matrix_maintenance1");
    let cooperative2_available = has_extension(c"VK_NV_cooperative_matrix2");
    let decode_vector_available = has_extension(c"VK_NV_cooperative_matrix_decode_vector");
    let mut split_barrier = FeatureBlock::<1> {
        s_type: 1_000_305_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut constant_data = FeatureBlock::<1> {
        s_type: 1_000_231_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut shader_abort = FeatureBlock::<1> {
        s_type: 1_000_233_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut device_fault = FeatureBlock::<2> {
        s_type: 1_000_573_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 2],
    };
    let mut bfloat16 = FeatureBlock::<3> {
        s_type: 1_000_141_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 3],
    };
    let mut float8 = FeatureBlock::<2> {
        s_type: 1_000_567_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 2],
    };
    let mut ocp = FeatureBlock::<4> {
        s_type: 1_000_672_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 4],
    };
    let mut replicated = FeatureBlock::<1> {
        s_type: 1_000_564_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut fma = FeatureBlock::<3> {
        s_type: 1_000_579_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 3],
    };
    let mut index64 = FeatureBlock::<1> {
        s_type: 1_000_627_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut raw_access = FeatureBlock::<1> {
        s_type: 1_000_555_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut cooperative_matrix = FeatureBlock::<2> {
        s_type: 1_000_506_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 2],
    };
    let mut cooperative_maintenance = FeatureBlock::<5> {
        s_type: 1_000_659_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 5],
    };
    let mut cooperative2 = FeatureBlock::<7> {
        s_type: 1_000_593_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 7],
    };
    let mut decode_vector = FeatureBlock::<1> {
        s_type: 1_000_689_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut query_tail: *mut std::ffi::c_void = std::ptr::null_mut();
    if split_barrier_available {
        query_tail = split_barrier.link(query_tail);
    }
    if constant_data_available {
        query_tail = constant_data.link(query_tail);
    }
    if shader_abort_available {
        query_tail = shader_abort.link(query_tail);
    }
    if device_fault_available {
        query_tail = device_fault.link(query_tail);
    }
    if bfloat16_available {
        query_tail = bfloat16.link(query_tail);
    }
    if float8_available {
        query_tail = float8.link(query_tail);
    }
    if ocp_available {
        query_tail = ocp.link(query_tail);
    }
    if replicated_available {
        query_tail = replicated.link(query_tail);
    }
    if fma_available {
        query_tail = fma.link(query_tail);
    }
    if index64_available {
        query_tail = index64.link(query_tail);
    }
    if raw_access_available {
        query_tail = raw_access.link(query_tail);
    }
    if cooperative_matrix_available {
        query_tail = cooperative_matrix.link(query_tail);
    }
    if cooperative_maintenance_available {
        query_tail = cooperative_maintenance.link(query_tail);
    }
    if cooperative2_available {
        query_tail = cooperative2.link(query_tail);
    }
    if decode_vector_available {
        query_tail = decode_vector.link(query_tail);
    }
    let mut features2 = vk::PhysicalDeviceFeatures2 {
        p_next: query_tail,
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(found.physical, &mut features2) };
    let split_barrier_enabled = split_barrier_available && split_barrier.flags[0] != 0;
    let constant_data_enabled = constant_data_available && constant_data.flags[0] != 0;
    let shader_abort_enabled = shader_abort_available && shader_abort.flags[0] != 0;
    let spirv_types = std::env::var("LAMPAS_PROBE_MODE").as_deref() == Ok("spirv-types");
    if spirv_types {
        let requirements = [
            (
                bfloat16_available && bfloat16.flags[0] != 0,
                "VK_KHR_shader_bfloat16 shaderBFloat16Type",
            ),
            (
                float8_available && float8.flags[0] != 0,
                "VK_EXT_shader_float8 shaderFloat8",
            ),
            (
                ocp_available && ocp.flags.iter().all(|value| *value != 0),
                "VK_EXT_shader_ocp_microscaling_types features",
            ),
            (
                replicated_available && replicated.flags[0] != 0,
                "VK_EXT_shader_replicated_composites shaderReplicatedComposites",
            ),
            (
                fma_available && fma.flags[1] != 0,
                "VK_KHR_shader_fma shaderFmaFloat32",
            ),
            (
                index64_available && index64.flags[0] != 0,
                "VK_EXT_shader_64bit_indexing shader64BitIndexing",
            ),
            (
                raw_access_available && raw_access.flags[0] != 0,
                "VK_NV_raw_access_chains shaderRawAccessChains",
            ),
        ];
        for (available, name) in requirements {
            if !available {
                return Err(format!("trace unsupported: missing {name}"));
            }
        }
    } else if !split_barrier_enabled || !constant_data_enabled {
        return Err(
            "trace unsupported: missing VK_EXT_shader_split_barrier or VK_KHR_shader_constant_data features"
                .to_owned(),
        );
    }
    let mut device_extensions = vec![ash::khr::swapchain::NAME.as_ptr()];
    let mut feature_tail: *mut std::ffi::c_void = std::ptr::null_mut();
    if split_barrier_available {
        feature_tail = split_barrier.link(feature_tail);
        device_extensions.push(c"VK_EXT_shader_split_barrier".as_ptr());
    }
    if constant_data_available {
        feature_tail = constant_data.link(feature_tail);
        device_extensions.push(c"VK_KHR_shader_constant_data".as_ptr());
    }
    if shader_abort_enabled {
        feature_tail = shader_abort.link(feature_tail);
    }
    if device_fault_available {
        feature_tail = device_fault.link(feature_tail);
        device_extensions.push(c"VK_KHR_device_fault".as_ptr());
    }
    if shader_abort_enabled {
        device_extensions.push(c"VK_KHR_shader_abort".as_ptr());
    }
    if bfloat16_available {
        feature_tail = bfloat16.link(feature_tail);
        device_extensions.push(c"VK_KHR_shader_bfloat16".as_ptr());
    }
    if float8_available {
        feature_tail = float8.link(feature_tail);
        device_extensions.push(c"VK_EXT_shader_float8".as_ptr());
    }
    if ocp_available {
        feature_tail = ocp.link(feature_tail);
        device_extensions.push(c"VK_EXT_shader_ocp_microscaling_types".as_ptr());
    }
    if replicated_available {
        feature_tail = replicated.link(feature_tail);
        device_extensions.push(c"VK_EXT_shader_replicated_composites".as_ptr());
    }
    if fma_available {
        feature_tail = fma.link(feature_tail);
        device_extensions.push(c"VK_KHR_shader_fma".as_ptr());
    }
    if index64_available {
        feature_tail = index64.link(feature_tail);
        device_extensions.push(c"VK_EXT_shader_64bit_indexing".as_ptr());
    }
    if raw_access_available {
        feature_tail = raw_access.link(feature_tail);
        device_extensions.push(c"VK_NV_raw_access_chains".as_ptr());
    }
    if cooperative_matrix_available {
        feature_tail = cooperative_matrix.link(feature_tail);
        device_extensions.push(c"VK_KHR_cooperative_matrix".as_ptr());
    }
    if cooperative_maintenance_available {
        feature_tail = cooperative_maintenance.link(feature_tail);
        device_extensions.push(c"VK_EXT_cooperative_matrix_maintenance1".as_ptr());
    }
    if cooperative2_available {
        feature_tail = cooperative2.link(feature_tail);
        device_extensions.push(c"VK_NV_cooperative_matrix2".as_ptr());
    }
    if decode_vector_available {
        feature_tail = decode_vector.link(feature_tail);
        device_extensions.push(c"VK_NV_cooperative_matrix_decode_vector".as_ptr());
    }
    let device_create = vk::DeviceCreateInfo {
        p_next: feature_tail,
        ..Default::default()
    }
    .queue_create_infos(&queue_create)
    .enabled_extension_names(&device_extensions);
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let mem_properties = unsafe { instance.get_physical_device_memory_properties(found.physical) };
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
    let shader_directory = std::path::PathBuf::from(
        std::env::var_os("LAMPAS_PROBE_SHADER_DIR")
            .ok_or_else(|| "LAMPAS_PROBE_SHADER_DIR is not set".to_owned())?,
    );
    let shader_name = std::env::var("LAMPAS_PROBE_SHADER")
        .unwrap_or_else(|_| "workgroup_trace.comp.spv".to_owned());
    let shader_path = shader_directory.join(shader_name);
    let shader_bytes = std::fs::read(&shader_path)
        .map_err(|error| format!("read {}: {error}", shader_path.display()))?;
    if !shader_bytes.len().is_multiple_of(4) {
        return Err("compute shader length is not a multiple of four".to_owned());
    }
    let shader_words: Vec<u32> = shader_bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect();
    let shader_module = unsafe {
        device.create_shader_module(
            &vk::ShaderModuleCreateInfo::default().code(&shader_words),
            None,
        )
    }
    .map_err(|error| format!("shader module: {error}"))?;
    let descriptor_layout = unsafe {
        device.create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default().bindings(&[
                vk::DescriptorSetLayoutBinding::default()
                    .binding(0)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE),
            ]),
            None,
        )
    }
    .map_err(|error| format!("descriptor set layout: {error}"))?;
    let compute_layout = unsafe {
        device.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo::default()
                .set_layouts(std::slice::from_ref(&descriptor_layout)),
            None,
        )
    }
    .map_err(|error| format!("pipeline layout: {error}"))?;
    let compute_pipeline = unsafe {
        device.create_compute_pipelines(
            vk::PipelineCache::null(),
            &[vk::ComputePipelineCreateInfo::default()
                .stage(
                    vk::PipelineShaderStageCreateInfo::default()
                        .stage(vk::ShaderStageFlags::COMPUTE)
                        .module(shader_module)
                        .name(c"main"),
                )
                .layout(compute_layout)],
            None,
        )
    }
    .map_err(|(_, error)| format!("compute pipeline: {error}"))?
    .into_iter()
    .next()
    .ok_or_else(|| "compute pipeline list is empty".to_owned())?;
    let output_buffer = unsafe {
        device.create_buffer(
            &vk::BufferCreateInfo::default()
                .size(32)
                .usage(vk::BufferUsageFlags::STORAGE_BUFFER)
                .sharing_mode(vk::SharingMode::EXCLUSIVE),
            None,
        )
    }
    .map_err(|error| format!("output buffer: {error}"))?;
    let output_requirements = unsafe { device.get_buffer_memory_requirements(output_buffer) };
    let output_memory_type = (0..mem_properties.memory_type_count)
        .find(|index| {
            output_requirements.memory_type_bits & (1 << index) != 0
                && mem_properties.memory_types[*index as usize]
                    .property_flags
                    .contains(
                        vk::MemoryPropertyFlags::HOST_VISIBLE
                            | vk::MemoryPropertyFlags::HOST_COHERENT,
                    )
        })
        .ok_or_else(|| {
            "trace unsupported: no host visible memory for the output buffer".to_owned()
        })?;
    let output_memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(output_requirements.size)
                .memory_type_index(output_memory_type),
            None,
        )
    }
    .map_err(|error| format!("output memory: {error}"))?;
    unsafe { device.bind_buffer_memory(output_buffer, output_memory, 0) }
        .map_err(|error| format!("bind output buffer: {error}"))?;
    let output_pointer =
        unsafe { device.map_memory(output_memory, 0, 32, vk::MemoryMapFlags::empty()) }
            .map_err(|error| format!("map output memory: {error}"))?;
    unsafe {
        std::ptr::write_bytes(output_pointer.cast::<u8>(), 0, 32);
        device.unmap_memory(output_memory);
    }
    let descriptor_pool = unsafe {
        device.create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo::default()
                .max_sets(1)
                .pool_sizes(&[vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::STORAGE_BUFFER,
                    descriptor_count: 1,
                }]),
            None,
        )
    }
    .map_err(|error| format!("descriptor pool: {error}"))?;
    let descriptor_sets = unsafe {
        device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(descriptor_pool)
                .set_layouts(std::slice::from_ref(&descriptor_layout)),
        )
    }
    .map_err(|error| format!("descriptor set: {error}"))?;
    let descriptor_set = descriptor_sets[0];
    let buffer_info = [vk::DescriptorBufferInfo::default()
        .buffer(output_buffer)
        .offset(0)
        .range(32)];
    let write = [vk::WriteDescriptorSet::default()
        .dst_set(descriptor_set)
        .dst_binding(0)
        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
        .buffer_info(&buffer_info)];
    unsafe { device.update_descriptor_sets(&write, &[]) };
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
            device.cmd_bind_pipeline(
                command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                compute_pipeline,
            );
            device.cmd_bind_descriptor_sets(
                command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                compute_layout,
                0,
                std::slice::from_ref(&descriptor_set),
                &[],
            );
            device.cmd_dispatch(command_buffer, 2, 1, 1);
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
