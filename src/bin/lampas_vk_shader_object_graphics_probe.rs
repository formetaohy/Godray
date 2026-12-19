#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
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
            let class_name = wide("lampas-vk-shader-object-graphics-probe");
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
            let title = wide("lampas vk shader object graphics probe");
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

fn read_spirv(directory: &Path, name: &str) -> Result<Vec<u8>, String> {
    let path = directory.join(name);
    let bytes =
        std::fs::read(&path).map_err(|error| format!("reading {}: {error}", path.display()))?;
    if bytes.len() % 4 != 0 || bytes.is_empty() {
        return Err(format!("{} is not aligned spirv", path.display()));
    }
    Ok(bytes)
}

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
}

fn has_extension(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    wanted: &std::ffi::CStr,
) -> Result<bool, String> {
    let properties = unsafe { instance.enumerate_device_extension_properties(physical) }
        .map_err(|error| format!("enumerate device extensions: {error}"))?;
    Ok(properties.iter().any(|property| {
        let name = unsafe { std::ffi::CStr::from_ptr(property.extension_name.as_ptr()) };
        name == wanted
    }))
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        if !has_extension(instance, physical, ash::ext::shader_object::NAME)?
            || !has_extension(instance, physical, ash::khr::swapchain::NAME)?
            || !has_extension(instance, physical, ash::ext::mesh_shader::NAME)?
        {
            continue;
        }
        let mut shader_object = vk::PhysicalDeviceShaderObjectFeaturesEXT::default();
        let mut mesh = vk::PhysicalDeviceMeshShaderFeaturesEXT::default();
        let mut features = vk::PhysicalDeviceFeatures2::default()
            .push_next(&mut shader_object)
            .push_next(&mut mesh);
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        let supported = features.features.geometry_shader == vk::TRUE
            && features.features.tessellation_shader == vk::TRUE;
        let shader_object_supported = shader_object.shader_object == vk::TRUE;
        let mesh_supported = mesh.mesh_shader == vk::TRUE;
        if !shader_object_supported || !mesh_supported || !supported {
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
        "shader object graphics unsupported: no physical device supports VK_EXT_shader_object with mesh, geometry, tessellation and present"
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

fn create_host_buffer(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    data: &[u8],
    usage: vk::BufferUsageFlags,
) -> Result<(vk::Buffer, vk::DeviceMemory), String> {
    let info = vk::BufferCreateInfo::default()
        .size(data.len().max(4) as u64)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = unsafe { device.create_buffer(&info, None) }
        .map_err(|error| format!("create buffer: {error}"))?;
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let memory_type = find_memory_type(
        instance,
        physical,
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
    .map_err(|error| format!("allocate buffer memory: {error}"))?;
    unsafe { device.bind_buffer_memory(buffer, memory, 0) }
        .map_err(|error| format!("bind buffer memory: {error}"))?;
    let pointer =
        unsafe { device.map_memory(memory, 0, buffer_size(data), vk::MemoryMapFlags::empty()) }
            .map_err(|error| format!("map buffer memory: {error}"))?;
    unsafe {
        std::ptr::copy_nonoverlapping(data.as_ptr(), pointer.cast::<u8>(), data.len());
        device.unmap_memory(memory);
    }
    Ok((buffer, memory))
}

fn buffer_size(data: &[u8]) -> u64 {
    data.len().max(4) as u64
}

fn create_objects(
    shaders: &ash::ext::shader_object::Device,
    specs: &[(
        &[u8],
        vk::ShaderStageFlags,
        vk::ShaderStageFlags,
        vk::ShaderCreateFlagsEXT,
    )],
    push_constants: bool,
) -> Result<Vec<vk::ShaderEXT>, String> {
    let push_ranges: Vec<vk::PushConstantRange> = specs
        .iter()
        .map(|(_, _, _, _)| {
            vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                .offset(0)
                .size(if push_constants { 16 } else { 0 })
        })
        .collect();
    let infos: Vec<vk::ShaderCreateInfoEXT<'_>> = specs
        .iter()
        .zip(push_ranges.iter())
        .map(|((code, stage, next_stage, flags), range)| {
            let mut info = vk::ShaderCreateInfoEXT::default()
                .flags(*flags)
                .stage(*stage)
                .next_stage(*next_stage)
                .code_type(vk::ShaderCodeTypeEXT::SPIRV)
                .code(code)
                .name(c"main");
            if range.size != 0 {
                info = info.push_constant_ranges(std::slice::from_ref(range));
            }
            info
        })
        .collect();
    unsafe { shaders.create_shaders(&infos, None) }.map_err(|(_, error)| {
        format!("shader object graphics unsupported: vkCreateShadersEXT: {error}")
    })
}

fn set_common_state(
    so: &ash::ext::shader_object::Device,
    device: &ash::Device,
    command: vk::CommandBuffer,
    extent: vk::Extent2D,
) {
    let viewport = vk::Viewport::default()
        .x(0.0)
        .y(0.0)
        .width(extent.width as f32)
        .height(extent.height as f32)
        .min_depth(0.0)
        .max_depth(1.0);
    let scissor = vk::Rect2D::default()
        .offset(vk::Offset2D::default())
        .extent(extent);
    let blend = vk::ColorBlendEquationEXT::default()
        .src_color_blend_factor(vk::BlendFactor::ONE)
        .dst_color_blend_factor(vk::BlendFactor::ONE)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE)
        .alpha_blend_op(vk::BlendOp::ADD);
    unsafe {
        so.cmd_set_viewport_with_count(command, &[viewport]);
        so.cmd_set_scissor_with_count(command, &[scissor]);
        so.cmd_set_rasterizer_discard_enable(command, false);
        so.cmd_set_stencil_test_enable(command, false);
        so.cmd_set_polygon_mode(command, vk::PolygonMode::FILL);
        so.cmd_set_rasterization_samples(command, vk::SampleCountFlags::TYPE_1);
        so.cmd_set_sample_mask(command, vk::SampleCountFlags::TYPE_1, &[1]);
        so.cmd_set_alpha_to_coverage_enable(command, false);
        so.cmd_set_alpha_to_one_enable(command, false);
        so.cmd_set_cull_mode(command, vk::CullModeFlags::NONE);
        so.cmd_set_front_face(command, vk::FrontFace::COUNTER_CLOCKWISE);
        so.cmd_set_depth_test_enable(command, false);
        so.cmd_set_depth_write_enable(command, false);
        so.cmd_set_depth_compare_op(command, vk::CompareOp::ALWAYS);
        so.cmd_set_depth_bounds_test_enable(command, false);
        so.cmd_set_depth_bias_enable(command, false);
        so.cmd_set_depth_clamp_enable(command, false);
        so.cmd_set_stencil_op(
            command,
            vk::StencilFaceFlags::FRONT_AND_BACK,
            vk::StencilOp::KEEP,
            vk::StencilOp::KEEP,
            vk::StencilOp::KEEP,
            vk::CompareOp::ALWAYS,
        );
        device.cmd_set_stencil_compare_mask(command, vk::StencilFaceFlags::FRONT_AND_BACK, 0xff);
        device.cmd_set_stencil_write_mask(command, vk::StencilFaceFlags::FRONT_AND_BACK, 0xff);
        device.cmd_set_stencil_reference(command, vk::StencilFaceFlags::FRONT_AND_BACK, 0);
        device.cmd_set_line_width(command, 1.0);
        device.cmd_set_depth_bias(command, 0.0, 0.0, 0.0);
        device.cmd_set_blend_constants(command, &[0.0, 0.0, 0.0, 0.0]);
        device.cmd_set_depth_bounds(command, 0.0, 1.0);
        so.cmd_set_logic_op_enable(command, false);
        so.cmd_set_logic_op(command, vk::LogicOp::COPY);
        so.cmd_set_color_blend_enable(command, 0, &[vk::FALSE]);
        so.cmd_set_color_blend_equation(command, 0, &[blend]);
        so.cmd_set_color_write_mask(
            command,
            0,
            &[vk::ColorComponentFlags::R
                | vk::ColorComponentFlags::G
                | vk::ColorComponentFlags::B
                | vk::ColorComponentFlags::A],
        );
        so.cmd_set_primitive_restart_enable(command, false);
        so.cmd_set_tessellation_domain_origin(command, vk::TessellationDomainOrigin::UPPER_LEFT);
        so.cmd_set_patch_control_points(command, 4);
    }
}

fn set_vertex_input(
    so: &ash::ext::shader_object::Device,
    command: vk::CommandBuffer,
    enabled: bool,
) {
    if enabled {
        let binding = vk::VertexInputBindingDescription2EXT::default()
            .binding(0)
            .stride(16)
            .input_rate(vk::VertexInputRate::VERTEX)
            .divisor(1);
        let attribute = vk::VertexInputAttributeDescription2EXT::default()
            .location(0)
            .binding(0)
            .format(vk::Format::R32G32B32A32_SFLOAT)
            .offset(0);
        unsafe { so.cmd_set_vertex_input(command, &[binding], &[attribute]) };
    } else {
        unsafe { so.cmd_set_vertex_input(command, &[], &[]) };
    }
}

fn bind_shaders(
    so: &ash::ext::shader_object::Device,
    command: vk::CommandBuffer,
    used: &[(vk::ShaderStageFlags, vk::ShaderEXT)],
) {
    let all = [
        vk::ShaderStageFlags::VERTEX,
        vk::ShaderStageFlags::TESSELLATION_CONTROL,
        vk::ShaderStageFlags::TESSELLATION_EVALUATION,
        vk::ShaderStageFlags::GEOMETRY,
        vk::ShaderStageFlags::FRAGMENT,
        vk::ShaderStageFlags::MESH_EXT,
    ];
    let nulls = vec![vk::ShaderEXT::null(); all.len()];
    let stages: Vec<vk::ShaderStageFlags> = used.iter().map(|(stage, _)| *stage).collect();
    let handles: Vec<vk::ShaderEXT> = used.iter().map(|(_, handle)| *handle).collect();
    unsafe {
        so.cmd_bind_shaders(command, &all, &nulls);
        so.cmd_bind_shaders(command, &stages, &handles);
    }
}

fn build_command(
    so: &ash::ext::shader_object::Device,
    mesh: &ash::ext::mesh_shader::Device,
    device: &ash::Device,
    command: vk::CommandBuffer,
    image: vk::Image,
    view: vk::ImageView,
    extent: vk::Extent2D,
    objects: &Objects,
    buffers: &Buffers,
    probe_layout: vk::PipelineLayout,
) -> Result<(), String> {
    let range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let to_color = vk::ImageMemoryBarrier::default()
        .old_layout(vk::ImageLayout::UNDEFINED)
        .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(range)
        .src_access_mask(vk::AccessFlags::empty())
        .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE);
    let to_present = vk::ImageMemoryBarrier::default()
        .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(range)
        .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
        .dst_access_mask(vk::AccessFlags::empty());
    let clear = vk::ClearValue {
        color: vk::ClearColorValue {
            float32: [0.1, 0.2, 0.3, 1.0],
        },
    };
    let attachment = vk::RenderingAttachmentInfo::default()
        .image_view(view)
        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::STORE)
        .clear_value(clear);
    let rendering = vk::RenderingInfo::default()
        .render_area(
            vk::Rect2D::default()
                .offset(vk::Offset2D::default())
                .extent(extent),
        )
        .layer_count(1)
        .color_attachments(std::slice::from_ref(&attachment));
    unsafe {
        device
            .begin_command_buffer(
                command,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .map_err(|error| format!("begin command buffer: {error}"))?;
        device.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            std::slice::from_ref(&to_color),
        );
        device.cmd_begin_rendering(command, &rendering);
        set_common_state(so, device, command, extent);

        set_vertex_input(so, command, true);
        so.cmd_set_primitive_topology(command, vk::PrimitiveTopology::TRIANGLE_LIST);
        so.cmd_bind_vertex_buffers2(command, 0, &[buffers.triangle], &[0], None, None);
        device.cmd_bind_index_buffer(command, buffers.index, 0, vk::IndexType::UINT32);
        bind_shaders(
            so,
            command,
            &[
                (vk::ShaderStageFlags::VERTEX, objects.main[0]),
                (vk::ShaderStageFlags::FRAGMENT, objects.main[1]),
            ],
        );
        let tint: Vec<u8> = [0.5f32, 0.25, 0.75, 1.0]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        device.cmd_push_constants(
            command,
            probe_layout,
            vk::ShaderStageFlags::FRAGMENT,
            0,
            &tint,
        );
        device.cmd_draw_indexed(command, 3, 1, 0, 0, 0);

        set_vertex_input(so, command, true);
        so.cmd_set_primitive_topology(command, vk::PrimitiveTopology::PATCH_LIST);
        so.cmd_set_patch_control_points(command, 4);
        so.cmd_bind_vertex_buffers2(command, 0, &[buffers.tess], &[0], None, None);
        bind_shaders(
            so,
            command,
            &[
                (vk::ShaderStageFlags::VERTEX, objects.tess[0]),
                (vk::ShaderStageFlags::TESSELLATION_CONTROL, objects.tess[1]),
                (
                    vk::ShaderStageFlags::TESSELLATION_EVALUATION,
                    objects.tess[2],
                ),
                (vk::ShaderStageFlags::FRAGMENT, objects.tess[3]),
            ],
        );
        device.cmd_draw(command, 4, 1, 0, 0);

        set_vertex_input(so, command, true);
        so.cmd_set_primitive_topology(command, vk::PrimitiveTopology::TRIANGLE_LIST);
        so.cmd_set_patch_control_points(command, 1);
        so.cmd_bind_vertex_buffers2(command, 0, &[buffers.geometry], &[0], None, None);
        bind_shaders(
            so,
            command,
            &[
                (vk::ShaderStageFlags::VERTEX, objects.geometry[0]),
                (vk::ShaderStageFlags::GEOMETRY, objects.geometry[1]),
                (vk::ShaderStageFlags::FRAGMENT, objects.geometry[2]),
            ],
        );
        device.cmd_draw(command, 3, 1, 0, 0);

        set_vertex_input(so, command, false);
        so.cmd_set_primitive_topology(command, vk::PrimitiveTopology::TRIANGLE_LIST);
        bind_shaders(
            so,
            command,
            &[
                (vk::ShaderStageFlags::MESH_EXT, objects.mesh[0]),
                (vk::ShaderStageFlags::FRAGMENT, objects.mesh[1]),
            ],
        );
        mesh.cmd_draw_mesh_tasks(command, 2, 1, 1);

        device.cmd_end_rendering(command);
        device.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            std::slice::from_ref(&to_present),
        );
        device
            .end_command_buffer(command)
            .map_err(|error| format!("end command buffer: {error}"))?;
    }
    Ok(())
}

struct Objects {
    main: [vk::ShaderEXT; 2],
    tess: [vk::ShaderEXT; 4],
    geometry: [vk::ShaderEXT; 3],
    mesh: [vk::ShaderEXT; 2],
}

struct Buffers {
    triangle: vk::Buffer,
    tess: vk::Buffer,
    geometry: vk::Buffer,
    index: vk::Buffer,
}

fn run() -> Result<(), String> {
    let shader_directory = PathBuf::from(
        std::env::var_os("LAMPAS_PROBE_SHADER_DIR")
            .ok_or_else(|| "LAMPAS_PROBE_SHADER_DIR is not set".to_owned())?,
    );
    let vert = read_spirv(&shader_directory, "vert.spv")?;
    let frag = read_spirv(&shader_directory, "frag.spv")?;
    let solid = read_spirv(&shader_directory, "solid.spv")?;
    let geom_vert = read_spirv(&shader_directory, "geom_vert.spv")?;
    let geom = read_spirv(&shader_directory, "geom.spv")?;
    let tess_vert = read_spirv(&shader_directory, "tess_vert.spv")?;
    let tess_tesc = read_spirv(&shader_directory, "tess_tesc.spv")?;
    let tess_tese = read_spirv(&shader_directory, "tess_tese.spv")?;
    let mesh_shader = read_spirv(&shader_directory, "mesh.spv")?;

    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-shader-object-graphics-probe")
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
    let mut shader_features =
        vk::PhysicalDeviceShaderObjectFeaturesEXT::default().shader_object(true);
    let mut mesh_features = vk::PhysicalDeviceMeshShaderFeaturesEXT::default().mesh_shader(true);
    let mut vulkan13 = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true);
    let features = vk::PhysicalDeviceFeatures::default()
        .geometry_shader(true)
        .tessellation_shader(true);
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        ash::ext::shader_object::NAME.as_ptr(),
        ash::ext::mesh_shader::NAME.as_ptr(),
    ];
    let device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions)
        .enabled_features(&features)
        .push_next(&mut shader_features)
        .push_next(&mut mesh_features)
        .push_next(&mut vulkan13);
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let so = ash::ext::shader_object::Device::new(&instance, &device);
    let mesh = ash::ext::mesh_shader::Device::new(&instance, &device);

    let formats =
        unsafe { surface_instance.get_physical_device_surface_formats(found.physical, surface) }
            .map_err(|error| format!("surface formats: {error}"))?;
    let format = formats.first().copied().unwrap_or(vk::SurfaceFormatKHR {
        format: vk::Format::B8G8R8A8_UNORM,
        color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
    });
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
            width: 64u32.clamp(
                capabilities.min_image_extent.width,
                capabilities.max_image_extent.width,
            ),
            height: 64u32.clamp(
                capabilities.min_image_extent.height,
                capabilities.max_image_extent.height,
            ),
        }
    };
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

    let link = vk::ShaderCreateFlagsEXT::LINK_STAGE;
    let no_task = vk::ShaderCreateFlagsEXT::from_raw(0x8);
    let main = create_objects(
        &so,
        &[
            (
                &vert,
                vk::ShaderStageFlags::VERTEX,
                vk::ShaderStageFlags::FRAGMENT,
                link,
            ),
            (
                &frag,
                vk::ShaderStageFlags::FRAGMENT,
                vk::ShaderStageFlags::empty(),
                link,
            ),
        ],
        true,
    )?;
    let tess = create_objects(
        &so,
        &[
            (
                &tess_vert,
                vk::ShaderStageFlags::VERTEX,
                vk::ShaderStageFlags::TESSELLATION_CONTROL,
                link,
            ),
            (
                &tess_tesc,
                vk::ShaderStageFlags::TESSELLATION_CONTROL,
                vk::ShaderStageFlags::TESSELLATION_EVALUATION,
                link,
            ),
            (
                &tess_tese,
                vk::ShaderStageFlags::TESSELLATION_EVALUATION,
                vk::ShaderStageFlags::FRAGMENT,
                link,
            ),
            (
                &solid,
                vk::ShaderStageFlags::FRAGMENT,
                vk::ShaderStageFlags::empty(),
                link,
            ),
        ],
        false,
    )?;
    let geometry = create_objects(
        &so,
        &[
            (
                &geom_vert,
                vk::ShaderStageFlags::VERTEX,
                vk::ShaderStageFlags::GEOMETRY,
                link,
            ),
            (
                &geom,
                vk::ShaderStageFlags::GEOMETRY,
                vk::ShaderStageFlags::FRAGMENT,
                link,
            ),
            (
                &solid,
                vk::ShaderStageFlags::FRAGMENT,
                vk::ShaderStageFlags::empty(),
                link,
            ),
        ],
        false,
    )?;
    let mesh_group = create_objects(
        &so,
        &[
            (
                &mesh_shader,
                vk::ShaderStageFlags::MESH_EXT,
                vk::ShaderStageFlags::FRAGMENT,
                link | no_task,
            ),
            (
                &solid,
                vk::ShaderStageFlags::FRAGMENT,
                vk::ShaderStageFlags::empty(),
                link,
            ),
        ],
        false,
    )?;
    let objects = Objects {
        main: [main[0], main[1]],
        tess: [tess[0], tess[1], tess[2], tess[3]],
        geometry: [geometry[0], geometry[1], geometry[2]],
        mesh: [mesh_group[0], mesh_group[1]],
    };

    let triangle_bytes: Vec<u8> = [
        -1.0f32, -1.0, 0.0, 1.0, 3.0, -1.0, 0.0, 1.0, -1.0, 3.0, 0.0, 1.0,
    ]
    .iter()
    .flat_map(|value| value.to_le_bytes())
    .collect();
    let tess_bytes: Vec<u8> = [
        0.0f32, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0,
    ]
    .iter()
    .flat_map(|value| value.to_le_bytes())
    .collect();
    let geometry_bytes: Vec<u8> = [
        0.0f32, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0,
    ]
    .iter()
    .flat_map(|value| value.to_le_bytes())
    .collect();
    let index_bytes: Vec<u8> = [0u32, 1, 2]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let (triangle, triangle_memory) = create_host_buffer(
        &instance,
        found.physical,
        &device,
        &triangle_bytes,
        vk::BufferUsageFlags::VERTEX_BUFFER,
    )?;
    let (tess_buffer, tess_memory) = create_host_buffer(
        &instance,
        found.physical,
        &device,
        &tess_bytes,
        vk::BufferUsageFlags::VERTEX_BUFFER,
    )?;
    let (geometry_buffer, geometry_memory) = create_host_buffer(
        &instance,
        found.physical,
        &device,
        &geometry_bytes,
        vk::BufferUsageFlags::VERTEX_BUFFER,
    )?;
    let (index_buffer, index_memory) = create_host_buffer(
        &instance,
        found.physical,
        &device,
        &index_bytes,
        vk::BufferUsageFlags::INDEX_BUFFER,
    )?;
    let buffers = Buffers {
        triangle,
        tess: tess_buffer,
        geometry: geometry_buffer,
        index: index_buffer,
    };
    let push_range = [vk::PushConstantRange::default()
        .stage_flags(vk::ShaderStageFlags::FRAGMENT)
        .offset(0)
        .size(16)];
    let probe_layout = unsafe {
        device.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&push_range),
            None,
        )
    }
    .map_err(|error| format!("pipeline layout: {error}"))?;

    let pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(found.queue_family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
            None,
        )
    }
    .map_err(|error| format!("command pool: {error}"))?;
    let commands = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("command buffers: {error}"))?;
    let command = commands[0];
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
                .reset_command_pool(pool, vk::CommandPoolResetFlags::empty())
                .map_err(|error| format!("reset pool: {error}"))?;
            build_command(
                &so,
                &mesh,
                &device,
                command,
                swapchain_images[image_index as usize],
                views[image_index as usize],
                extent,
                &objects,
                &buffers,
                probe_layout,
            )?;
            let wait = [acquire];
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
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
        for shader in objects
            .main
            .into_iter()
            .chain(objects.tess)
            .chain(objects.geometry)
            .chain(objects.mesh)
        {
            so.destroy_shader(shader, None);
        }
        device.destroy_semaphore(acquire, None);
        device.destroy_semaphore(rendered, None);
        device.destroy_command_pool(pool, None);
        for view in views {
            device.destroy_image_view(view, None);
        }
        swapchain_device.destroy_swapchain(swapchain, None);
        for memory in [triangle_memory, tess_memory, geometry_memory, index_memory] {
            device.free_memory(memory, None);
        }
        for buffer in [
            buffers.triangle,
            buffers.tess,
            buffers.geometry,
            buffers.index,
        ] {
            device.destroy_buffer(buffer, None);
        }
        device.destroy_pipeline_layout(probe_layout, None);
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
