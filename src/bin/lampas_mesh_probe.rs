#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::path::PathBuf;
use std::process::ExitCode;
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
            let class_name = wide("lampas-mesh-probe");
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
            let title = wide("lampas mesh probe");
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

fn read_spirv(path: &std::path::Path) -> Result<Vec<u32>, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("reading {}: {error}", path.display()))?;
    if bytes.len() % 4 != 0 || bytes.len() < 4 {
        return Err(format!("{} is not aligned spirv", path.display()));
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect())
}

fn main() -> ExitCode {
    let mode = std::env::var("LAMPAS_PROBE_MODE").unwrap_or_else(|_| "direct".to_owned());
    let shader = std::env::var("LAMPAS_PROBE_SHADER")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("mesh.spv"));
    match run(&mode, &shader) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("probe error: {message}");
            ExitCode::FAILURE
        }
    }
}

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
}

fn run(mode: &str, shader_path: &std::path::Path) -> Result<(), String> {
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-mesh-probe")
        .api_version(vk::API_VERSION_1_1);
    let available: Vec<vk::ExtensionProperties> = unsafe {
        entry
            .enumerate_instance_extension_properties(None)
            .map_err(|error| format!("instance extensions: {error}"))?
    };
    let headless_supported = available.iter().any(|entry| {
        let name = unsafe { std::ffi::CStr::from_ptr(entry.extension_name.as_ptr()) };
        name == ash::ext::headless_surface::NAME
    });
    let instance_extensions = match headless_supported {
        true => vec![
            ash::khr::surface::NAME.as_ptr(),
            ash::ext::headless_surface::NAME.as_ptr(),
        ],
        false => vec![
            ash::khr::surface::NAME.as_ptr(),
            ash::khr::win32_surface::NAME.as_ptr(),
        ],
    };
    let validation = [c"VK_LAYER_KHRONOS_validation".as_ptr()];
    let use_validation = std::env::var_os("LAMPAS_PROBE_VALIDATE").is_some();
    let create = {
        let create = vk::InstanceCreateInfo::default()
            .application_info(&application)
            .enabled_extension_names(&instance_extensions);
        match use_validation {
            true => create.enabled_layer_names(&validation),
            false => create,
        }
    };
    let instance = unsafe { entry.create_instance(&create, None) }
        .map_err(|error| format!("vkCreateInstance: {error}"))?;
    let surface_instance = ash::khr::surface::Instance::new(&entry, &instance);
    let surface = match headless_supported {
        true => {
            let headless = ash::ext::headless_surface::Instance::new(&entry, &instance);
            let surface_create = vk::HeadlessSurfaceCreateInfoEXT::default();
            unsafe { headless.create_headless_surface(&surface_create, None) }
                .map_err(|error| format!("vkCreateHeadlessSurfaceEXT: {error}"))?
        }
        false => {
            let win32 = ash::khr::win32_surface::Instance::new(&entry, &instance);
            let surface_create = vk::Win32SurfaceCreateInfoKHR::default()
                .hinstance(unsafe { GetModuleHandleW(std::ptr::null()) } as _)
                .hwnd(window.handle as _);
            unsafe { win32.create_win32_surface(&surface_create, None) }
                .map_err(|error| format!("vkCreateWin32SurfaceKHR: {error}"))?
        }
    };
    let tessellation = mode.starts_with("tess");
    let found = find_physical(&instance, &surface_instance, surface, tessellation)?;
    let priorities = [1.0f32];
    let queue_create = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities)];
    let mut mesh_features = vk::PhysicalDeviceMeshShaderFeaturesEXT::default()
        .mesh_shader(true)
        .task_shader(false);
    let mut features = vk::PhysicalDeviceFeatures::default();
    if tessellation {
        features.tessellation_shader = vk::TRUE;
    }
    let device_extensions = match tessellation {
        true => vec![ash::khr::swapchain::NAME.as_ptr()],
        false => vec![
            ash::khr::swapchain::NAME.as_ptr(),
            ash::ext::mesh_shader::NAME.as_ptr(),
        ],
    };
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions)
        .enabled_features(&features);
    if !tessellation {
        device_create = device_create.push_next(&mut mesh_features);
    }
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let mesh = ash::ext::mesh_shader::Device::new(&instance, &device);
    let formats =
        unsafe { surface_instance.get_physical_device_surface_formats(found.physical, surface) }
            .map_err(|error| format!("surface formats: {error}"))?;
    let format = formats.first().copied().unwrap_or(vk::SurfaceFormatKHR {
        format: vk::Format::B8G8R8A8_UNORM,
        color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
    });
    let surface_create = vk::SwapchainCreateInfoKHR::default()
        .surface(surface)
        .min_image_count(2)
        .image_format(format.format)
        .image_color_space(format.color_space)
        .image_extent(vk::Extent2D {
            width: 64,
            height: 64,
        })
        .image_array_layers(1)
        .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
        .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
        .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
        .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
        .present_mode(vk::PresentModeKHR::FIFO)
        .clipped(true);
    let swapchain = unsafe { swapchain_device.create_swapchain(&surface_create, None) }
        .map_err(|error| format!("vkCreateSwapchainKHR: {error}"))?;
    let images = unsafe { swapchain_device.get_swapchain_images(swapchain) }
        .map_err(|error| format!("swapchain images: {error}"))?;
    let mut views = Vec::new();
    for image in &images {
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
    let mesh_module = match tessellation {
        true => None,
        false => {
            let spirv = read_spirv(shader_path)?;
            let module_create = vk::ShaderModuleCreateInfo::default().code(&spirv);
            Some(
                unsafe { device.create_shader_module(&module_create, None) }
                    .map_err(|error| format!("shader module: {error}"))?,
            )
        }
    };
    let tess_modules = match tessellation {
        true => {
            let names = ["vert", "tesc", "tese"];
            let mut modules = Vec::new();
            for name in names {
                let path = shader_path
                    .parent()
                    .map(|parent| parent.join(format!("{name}.spv")))
                    .unwrap_or_else(|| PathBuf::from(format!("{name}.spv")));
                let code = read_spirv(&path)?;
                let create = vk::ShaderModuleCreateInfo::default().code(&code);
                modules.push(
                    unsafe { device.create_shader_module(&create, None) }
                        .map_err(|error| format!("tessellation {name} module: {error}"))?,
                );
            }
            Some(modules)
        }
        false => None,
    };
    let layout_create = vk::PipelineLayoutCreateInfo::default();
    let pipeline_layout = unsafe { device.create_pipeline_layout(&layout_create, None) }
        .map_err(|error| format!("pipeline layout: {error}"))?;
    let attachment = vk::AttachmentDescription::default()
        .format(format.format)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(vk::AttachmentLoadOp::DONT_CARE)
        .store_op(vk::AttachmentStoreOp::STORE)
        .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
        .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .final_layout(vk::ImageLayout::PRESENT_SRC_KHR);
    let attachments = [attachment];
    let color_reference = vk::AttachmentReference::default()
        .attachment(0)
        .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
    let color_references = [color_reference];
    let subpass = vk::SubpassDescription::default()
        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
        .color_attachments(&color_references);
    let subpasses = [subpass];
    let pass_create = vk::RenderPassCreateInfo::default()
        .attachments(&attachments)
        .subpasses(&subpasses);
    let render_pass = unsafe { device.create_render_pass(&pass_create, None) }
        .map_err(|error| format!("render pass: {error}"))?;
    let mut framebuffers = Vec::new();
    for view in &views {
        let view_attachments = [*view];
        let framebuffer_create = vk::FramebufferCreateInfo::default()
            .render_pass(render_pass)
            .attachments(&view_attachments)
            .width(64)
            .height(64)
            .layers(1);
        framebuffers.push(
            unsafe { device.create_framebuffer(&framebuffer_create, None) }
                .map_err(|error| format!("framebuffer: {error}"))?,
        );
    }
    let mesh_stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::MESH_EXT)
        .module(mesh_module.unwrap_or_default())
        .name(c"main");
    let tess_flags = [
        vk::ShaderStageFlags::VERTEX,
        vk::ShaderStageFlags::TESSELLATION_CONTROL,
        vk::ShaderStageFlags::TESSELLATION_EVALUATION,
    ];
    let tess_stages: Vec<vk::PipelineShaderStageCreateInfo> = match &tess_modules {
        Some(modules) => modules
            .iter()
            .zip(tess_flags)
            .map(|(entry, flag)| {
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(flag)
                    .module(*entry)
                    .name(c"main")
            })
            .collect(),
        None => Vec::new(),
    };
    let stages: &[vk::PipelineShaderStageCreateInfo] = match tessellation {
        true => &tess_stages,
        false => std::slice::from_ref(&mesh_stage),
    };
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let mut input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default();
    if tessellation {
        input_assembly = input_assembly
            .topology(vk::PrimitiveTopology::PATCH_LIST)
            .primitive_restart_enable(false);
    }
    let tessellation_state = vk::PipelineTessellationStateCreateInfo::default()
        .patch_control_points(4);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let rasterization = vk::PipelineRasterizationStateCreateInfo::default()
        .rasterizer_discard_enable(true)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let mut pipeline_create = vk::GraphicsPipelineCreateInfo::default()
        .stages(stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&input_assembly)
        .viewport_state(&viewport)
        .rasterization_state(&rasterization)
        .multisample_state(&multisample)
        .dynamic_state(&dynamic)
        .layout(pipeline_layout)
        .render_pass(render_pass);
    if tessellation {
        pipeline_create = pipeline_create.tessellation_state(&tessellation_state);
    }
    let pipeline = unsafe {
        device
            .create_graphics_pipelines(vk::PipelineCache::null(), &[pipeline_create], None)
            .map_err(|(_, error)| format!("graphics pipeline: {error}"))?
    }[0];
    let pool_create = vk::CommandPoolCreateInfo::default()
        .queue_family_index(found.queue_family)
        .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
    let pool = unsafe { device.create_command_pool(&pool_create, None) }
        .map_err(|error| format!("command pool: {error}"))?;
    let allocate = vk::CommandBufferAllocateInfo::default()
        .command_pool(pool)
        .level(vk::CommandBufferLevel::PRIMARY)
        .command_buffer_count(images.len() as u32);
    let buffers = unsafe { device.allocate_command_buffers(&allocate) }
        .map_err(|error| format!("command buffers: {error}"))?;
    let fence_create = vk::FenceCreateInfo::default();
    let fence = unsafe { device.create_fence(&fence_create, None) }
        .map_err(|error| format!("fence: {error}"))?;
    let semaphore_create = vk::SemaphoreCreateInfo::default();
    let acquire_semaphore = unsafe { device.create_semaphore(&semaphore_create, None) }
        .map_err(|error| format!("semaphore: {error}"))?;
    let render_semaphore = unsafe { device.create_semaphore(&semaphore_create, None) }
        .map_err(|error| format!("semaphore: {error}"))?;
    let indirect = match mode {
        "indirect" => Some(build_indirect(&device, found.physical, &instance)?),
        _ => None,
    };
    for (index, command_buffer) in buffers.iter().enumerate() {
        record(
            &device,
            &mesh,
            *command_buffer,
            render_pass,
            framebuffers[index],
            pipeline,
            indirect.as_ref(),
            mode,
        )?;
    }
    let _ = &window;
    while KEEP_RUNNING.load(Ordering::SeqCst) {
        pump_messages();
        let (image_index, _) = unsafe {
            swapchain_device.acquire_next_image(swapchain, u64::MAX, acquire_semaphore, fence)
        }
        .map_err(|error| format!("acquire: {error}"))?;
        unsafe {
            device
                .wait_for_fences(&[fence], true, u64::MAX)
                .map_err(|error| format!("fence wait: {error}"))?;
            device
                .reset_fences(&[fence])
                .map_err(|error| format!("fence reset: {error}"))?;
        }
        let command_buffer = buffers[image_index as usize];
        let waits = [acquire_semaphore];
        let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
        let command_buffers = [command_buffer];
        let signals = [render_semaphore];
        let submits = [vk::SubmitInfo::default()
            .wait_semaphores(&waits)
            .wait_dst_stage_mask(&wait_stages)
            .command_buffers(&command_buffers)
            .signal_semaphores(&signals)];
        unsafe {
            device
                .queue_submit(queue, &submits, fence)
                .map_err(|error| format!("submit: {error}"))?;
        }
        let swapchains = [swapchain];
        let image_indices = [image_index];
        let present = vk::PresentInfoKHR::default()
            .wait_semaphores(&signals)
            .swapchains(&swapchains)
            .image_indices(&image_indices);
        let outcome = unsafe { swapchain_device.queue_present(queue, &present) };
        match outcome {
            Ok(_) | Err(vk::Result::SUBOPTIMAL_KHR) => {}
            Err(error) => return Err(format!("present: {error}")),
        }
    }
    unsafe {
        device.device_wait_idle().ok();
    }
    Ok(())
}

struct Indirect {
    buffer: vk::Buffer,
    _memory: vk::DeviceMemory,
}

fn build_indirect(
    device: &ash::Device,
    physical: vk::PhysicalDevice,
    instance: &ash::Instance,
) -> Result<Indirect, String> {
    let create = vk::BufferCreateInfo::default()
        .size(24)
        .usage(vk::BufferUsageFlags::INDIRECT_BUFFER)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = unsafe { device.create_buffer(&create, None) }
        .map_err(|error| format!("indirect buffer: {error}"))?;
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let properties = unsafe { instance.get_physical_device_memory_properties(physical) };
    let wanted = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    let memory_type = (0..properties.memory_type_count)
        .find(|index| {
            requirements.memory_type_bits & (1 << index) != 0
                && properties.memory_types[*index as usize]
                    .property_flags
                    .contains(wanted)
        })
        .ok_or_else(|| "no host visible memory type for indirect buffer".to_owned())?;
    let allocate = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type);
    let memory = unsafe { device.allocate_memory(&allocate, None) }
        .map_err(|error| format!("indirect memory: {error}"))?;
    unsafe {
        device
            .bind_buffer_memory(buffer, memory, 0)
            .map_err(|error| format!("indirect bind: {error}"))?;
        let pointer = device
            .map_memory(memory, 0, 24, vk::MemoryMapFlags::empty())
            .map_err(|error| format!("indirect map: {error}"))?;
        let words: [u32; 6] = [2, 1, 1, 1, 1, 1];
        std::ptr::copy_nonoverlapping(words.as_ptr(), pointer.cast::<u32>(), 6);
        device.unmap_memory(memory);
    }
    Ok(Indirect {
        buffer,
        _memory: memory,
    })
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    tessellation: bool,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        let queue_count =
            unsafe { instance.get_physical_device_queue_family_properties(physical) }.len();
        for family in 0..queue_count as u32 {
            let properties =
                unsafe { instance.get_physical_device_queue_family_properties(physical) };
            let supports_graphics = properties[family as usize]
                .queue_flags
                .contains(vk::QueueFlags::GRAPHICS);
            let present = unsafe {
                surface_instance.get_physical_device_surface_support(physical, family, surface)
            }
            .unwrap_or(false);
            if !supports_graphics || !present {
                continue;
            }
            let extension_names =
                unsafe { instance.enumerate_device_extension_properties(physical) }
                    .map_err(|error| format!("device extensions: {error}"))?;
            let swapchain = extension_names.iter().any(|entry| {
                let name = unsafe { std::ffi::CStr::from_ptr(entry.extension_name.as_ptr()) };
                name == ash::khr::swapchain::NAME
            });
            if !swapchain {
                continue;
            }
            if tessellation {
                let features = unsafe { instance.get_physical_device_features(physical) };
                if features.tessellation_shader == vk::TRUE {
                    return Ok(Found {
                        physical,
                        queue_family: family,
                    });
                }
                continue;
            }
            let mesh = extension_names.iter().any(|entry| {
                let name = unsafe { std::ffi::CStr::from_ptr(entry.extension_name.as_ptr()) };
                name == ash::ext::mesh_shader::NAME
            });
            if mesh {
                return Ok(Found {
                    physical,
                    queue_family: family,
                });
            }
        }
    }
    match tessellation {
        true => Err("no physical device supports tessellation with a present queue".to_owned()),
        false => {
            Err("no physical device supports VK_EXT_mesh_shader with a present queue".to_owned())
        }
    }
}

fn record(
    device: &ash::Device,
    mesh: &ash::ext::mesh_shader::Device,
    command_buffer: vk::CommandBuffer,
    render_pass: vk::RenderPass,
    framebuffer: vk::Framebuffer,
    pipeline: vk::Pipeline,
    indirect: Option<&Indirect>,
    mode: &str,
) -> Result<(), String> {
    let begin =
        vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::SIMULTANEOUS_USE);
    unsafe {
        device
            .begin_command_buffer(command_buffer, &begin)
            .map_err(|error| format!("begin command buffer: {error}"))?;
    }
    let area = vk::Rect2D {
        offset: vk::Offset2D { x: 0, y: 0 },
        extent: vk::Extent2D {
            width: 64,
            height: 64,
        },
    };
    let pass_begin = vk::RenderPassBeginInfo::default()
        .render_pass(render_pass)
        .framebuffer(framebuffer)
        .render_area(area);
    unsafe {
        device.cmd_begin_render_pass(command_buffer, &pass_begin, vk::SubpassContents::INLINE);
        device.cmd_bind_pipeline(command_buffer, vk::PipelineBindPoint::GRAPHICS, pipeline);
    }
    match (mode, indirect) {
        ("indirect", Some(indirect)) => unsafe {
            mesh.cmd_draw_mesh_tasks_indirect(command_buffer, indirect.buffer, 0, 2, 12);
        },
        (tess, _) if tess.starts_with("tess") => unsafe {
            device.cmd_draw(command_buffer, 16, 3, 0, 0);
        },
        _ => unsafe {
            mesh.cmd_draw_mesh_tasks(command_buffer, 2, 1, 1);
        },
    }
    unsafe {
        device.cmd_end_render_pass(command_buffer);
        device
            .end_command_buffer(command_buffer)
            .map_err(|error| format!("end command buffer: {error}"))?;
    }
    Ok(())
}

const _: fn() = || {
    let _ = std::mem::size_of::<*const c_void>();
};
