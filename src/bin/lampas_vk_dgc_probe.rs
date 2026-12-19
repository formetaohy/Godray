#![cfg(target_os = "windows")]

use std::ffi::{CStr, c_void};
use std::path::{Path, PathBuf};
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

const EXT_FEATURES: i32 = 1_000_572_000;
const EXT_MEMORY_REQUIREMENTS_INFO: i32 = 1_000_572_002;
const EXT_GENERATED_INFO: i32 = 1_000_572_004;
const EXT_LAYOUT_CREATE_INFO: i32 = 1_000_572_006;
const EXT_LAYOUT_TOKEN: i32 = 1_000_572_007;
const EXT_PIPELINE_INFO: i32 = 1_000_572_013;
const NV_FEATURES: i32 = 1_000_277_007;
const MEMORY_REQUIREMENTS_2: i32 = 1_000_146_003;
const PREPROCESS_BUFFER_USAGE: u32 = 0x8000_0000;
const COMMAND_PREPROCESS_STAGE: u32 = 0x0002_0000;
const COMMAND_PREPROCESS_WRITE: u32 = 0x0004_0000;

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
            let class_name = wide("lampas-vk-dgc-probe");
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
            let title = wide("lampas vk dgc probe");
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

fn read_spirv(directory: &Path, name: &str) -> Result<Vec<u32>, String> {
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

#[repr(C)]
struct ExtFeatures {
    s_type: i32,
    p_next: *mut c_void,
    device_generated_commands: u32,
    dynamic_generated_pipeline_layout: u32,
}

#[repr(C)]
struct NvFeatures {
    s_type: i32,
    p_next: *mut c_void,
    device_generated_commands: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Ext,
    Nv,
}

impl Mode {
    fn from_environment() -> Result<Self, String> {
        match std::env::var("LAMPAS_PROBE_DGC_MODE")
            .unwrap_or_else(|_| "ext".to_owned())
            .as_str()
        {
            "ext" => Ok(Self::Ext),
            "nv" => Ok(Self::Nv),
            other => Err(format!("unknown LAMPAS_PROBE_DGC_MODE {other}")),
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Ext => "EXT",
            Self::Nv => "NV",
        }
    }
}

#[repr(C)]
struct ExtMemoryRequirementsInfo {
    s_type: i32,
    p_next: *const c_void,
    execution_set: u64,
    layout: u64,
    max_sequence_count: u32,
    max_draw_count: u32,
}

#[repr(C)]
struct ExtMemoryRequirements2 {
    s_type: i32,
    p_next: *mut c_void,
    memory_requirements: vk::MemoryRequirements,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ExtVertexBufferToken {
    binding: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ExtIndexBufferToken {
    mode: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
union ExtTokenData {
    vertex: *const ExtVertexBufferToken,
    index: *const ExtIndexBufferToken,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ExtLayoutToken {
    s_type: i32,
    p_next: *const c_void,
    kind: i32,
    data: ExtTokenData,
    offset: u32,
}

#[repr(C)]
struct ExtLayoutCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    flags: u32,
    shader_stages: u32,
    indirect_stride: u32,
    pipeline_layout: u64,
    token_count: u32,
    p_tokens: *const ExtLayoutToken,
}

#[repr(C)]
struct ExtPipelineInfo {
    s_type: i32,
    p_next: *mut c_void,
    pipeline: u64,
}

#[repr(C)]
struct ExtGeneratedInfo {
    s_type: i32,
    p_next: *const c_void,
    shader_stages: u32,
    execution_set: u64,
    layout: u64,
    indirect_address: u64,
    indirect_address_size: u64,
    preprocess_address: u64,
    preprocess_size: u64,
    max_sequence_count: u32,
    sequence_count_address: u64,
    max_draw_count: u32,
}

type FnGetRequirements =
    unsafe extern "system" fn(u64, *const ExtMemoryRequirementsInfo, *mut ExtMemoryRequirements2);
type FnCreateLayout =
    unsafe extern "system" fn(u64, *const ExtLayoutCreateInfo, *const c_void, *mut u64) -> i32;
type FnDestroyLayout = unsafe extern "system" fn(u64, u64, *const c_void);
type FnExecute = unsafe extern "system" fn(vk::CommandBuffer, u32, *const ExtGeneratedInfo);
type FnGetRequirementsNv = unsafe extern "system" fn(
    u64,
    *const vk::GeneratedCommandsMemoryRequirementsInfoNV<'_>,
    *mut ExtMemoryRequirements2,
);
type FnCreateLayoutNv = unsafe extern "system" fn(
    u64,
    *const vk::IndirectCommandsLayoutCreateInfoNV<'_>,
    *const c_void,
    *mut vk::IndirectCommandsLayoutNV,
) -> i32;
type FnDestroyLayoutNv =
    unsafe extern "system" fn(u64, vk::IndirectCommandsLayoutNV, *const c_void);
type FnExecuteNv =
    unsafe extern "system" fn(vk::CommandBuffer, u32, *const vk::GeneratedCommandsInfoNV<'_>);
type FnCmdPreprocessNv =
    unsafe extern "system" fn(vk::CommandBuffer, *const vk::GeneratedCommandsInfoNV<'_>);

enum Prepared {
    Ext {
        layout: u64,
        indirect_address: u64,
        indirect_size: u64,
        preprocess_address: u64,
        preprocess_size: u64,
        destroy: FnDestroyLayout,
        execute: FnExecute,
    },
    Nv {
        layout: vk::IndirectCommandsLayoutNV,
        stream: vk::Buffer,
        preprocess: vk::Buffer,
        preprocess_size: u64,
        destroy: FnDestroyLayoutNv,
        preprocess_commands: FnCmdPreprocessNv,
        execute: FnExecuteNv,
    },
}

fn load_proc<T: Copy>(
    instance: &ash::Instance,
    device: vk::Device,
    name: &CStr,
) -> Result<T, String> {
    let pointer = unsafe { instance.get_device_proc_addr(device, name.as_ptr()) }
        .ok_or_else(|| format!("{:?} is unavailable", name))?;
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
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

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    mode: Mode,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    let extension = match mode {
        Mode::Ext => c"VK_EXT_device_generated_commands",
        Mode::Nv => c"VK_NV_device_generated_commands",
    };
    for physical in physicals {
        if !has_extension(instance, physical, extension)?
            || !has_extension(instance, physical, ash::khr::swapchain::NAME)?
        {
            continue;
        }
        let mut ext = ExtFeatures {
            s_type: EXT_FEATURES,
            p_next: std::ptr::null_mut(),
            device_generated_commands: 0,
            dynamic_generated_pipeline_layout: 0,
        };
        let mut nv = NvFeatures {
            s_type: NV_FEATURES,
            p_next: std::ptr::null_mut(),
            device_generated_commands: 0,
        };
        let mut vk12 = vk::PhysicalDeviceVulkan12Features::default();
        match mode {
            Mode::Ext => vk12.p_next = (&mut ext as *mut ExtFeatures).cast(),
            Mode::Nv => vk12.p_next = (&mut nv as *mut NvFeatures).cast(),
        }
        let mut features = vk::PhysicalDeviceFeatures2 {
            p_next: (&mut vk12 as *mut vk::PhysicalDeviceVulkan12Features).cast(),
            ..Default::default()
        };
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        let commands = match mode {
            Mode::Ext => ext.device_generated_commands == vk::TRUE,
            Mode::Nv => nv.device_generated_commands == vk::TRUE,
        };
        if vk12.buffer_device_address != vk::TRUE || !commands {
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
    Err(format!(
        "dgc unsupported: no physical device supports {} with buffer device address and present",
        mode.label()
    ))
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

fn create_device_buffer(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    data: &[u8],
    usage: vk::BufferUsageFlags,
    usage2: Option<u64>,
) -> Result<(vk::Buffer, vk::DeviceMemory, u64), String> {
    let size = data.len().max(16) as u64;
    let usage = usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
    let mut usage2_info = usage2.map(|extra| {
        vk::BufferUsageFlags2CreateInfoKHR::default().usage(vk::BufferUsageFlags2KHR::from_raw(
            u64::from(usage.as_raw()) | extra,
        ))
    });
    let mut info = vk::BufferCreateInfo::default()
        .size(size)
        .usage(match usage2_info {
            Some(_) => vk::BufferUsageFlags::empty(),
            None => usage,
        })
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    if let Some(usage2_info) = usage2_info.as_mut() {
        info = info.push_next(usage2_info);
    }
    let buffer = unsafe { device.create_buffer(&info, None) }
        .map_err(|error| format!("create buffer: {error}"))?;
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let memory_type = find_memory_type(
        instance,
        physical,
        &requirements,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let mut flags =
        vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
    let memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(memory_type)
                .push_next(&mut flags),
            None,
        )
    }
    .map_err(|error| format!("allocate buffer memory: {error}"))?;
    unsafe { device.bind_buffer_memory(buffer, memory, 0) }
        .map_err(|error| format!("bind buffer memory: {error}"))?;
    if !data.is_empty() {
        let pointer = unsafe { device.map_memory(memory, 0, size, vk::MemoryMapFlags::empty()) }
            .map_err(|error| format!("map buffer memory: {error}"))?;
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), pointer.cast::<u8>(), data.len());
            device.unmap_memory(memory);
        }
    }
    let address = unsafe {
        device.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer))
    };
    Ok((buffer, memory, address))
}

fn write_u64(data: &mut [u8], offset: usize, value: u64) {
    data[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn write_u32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn run() -> Result<(), String> {
    let shader_directory = PathBuf::from(
        std::env::var_os("LAMPAS_PROBE_SHADER_DIR")
            .ok_or_else(|| "LAMPAS_PROBE_SHADER_DIR is not set".to_owned())?,
    );
    let vert = read_spirv(&shader_directory, "vert.spv")?;
    let frag = read_spirv(&shader_directory, "frag.spv")?;
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-dgc-probe")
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
    let mode = Mode::from_environment()?;
    let found = find_physical(&instance, &surface_instance, surface, mode)?;
    let priorities = [1.0f32];
    let queue_create = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities)];
    let mut vk12 = vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true);
    let mut ext_features = ExtFeatures {
        s_type: EXT_FEATURES,
        p_next: std::ptr::null_mut(),
        device_generated_commands: 0,
        dynamic_generated_pipeline_layout: 0,
    };
    let mut nv_features = NvFeatures {
        s_type: NV_FEATURES,
        p_next: std::ptr::null_mut(),
        device_generated_commands: 0,
    };
    let extension_name = match mode {
        Mode::Ext => {
            ext_features.device_generated_commands = 1;
            vk12.p_next = (&mut ext_features as *mut ExtFeatures).cast();
            c"VK_EXT_device_generated_commands"
        }
        Mode::Nv => {
            nv_features.device_generated_commands = 1;
            vk12.p_next = (&mut nv_features as *mut NvFeatures).cast();
            c"VK_NV_device_generated_commands"
        }
    };
    let device_extensions = [ash::khr::swapchain::NAME.as_ptr(), extension_name.as_ptr()];
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions);
    device_create.p_next = (&vk12 as *const vk::PhysicalDeviceVulkan12Features).cast();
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
    let images = unsafe { swapchain_device.get_swapchain_images(swapchain) }
        .map_err(|error| format!("swapchain images: {error}"))?;
    let mut views = Vec::new();
    for image in &images {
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
    let render_pass = unsafe {
        device.create_render_pass(
            &vk::RenderPassCreateInfo::default()
                .attachments(std::slice::from_ref(&attachment))
                .subpasses(std::slice::from_ref(&subpass))
                .dependencies(std::slice::from_ref(&dependency)),
            None,
        )
    }
    .map_err(|error| format!("render pass: {error}"))?;
    let mut framebuffers = Vec::new();
    for view in &views {
        framebuffers.push(
            unsafe {
                device.create_framebuffer(
                    &vk::FramebufferCreateInfo::default()
                        .render_pass(render_pass)
                        .attachments(std::slice::from_ref(view))
                        .width(extent.width)
                        .height(extent.height)
                        .layers(1),
                    None,
                )
            }
            .map_err(|error| format!("framebuffer: {error}"))?,
        );
    }
    let vert_module = unsafe {
        device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&vert), None)
    }
    .map_err(|error| format!("vertex shader module: {error}"))?;
    let frag_module = unsafe {
        device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&frag), None)
    }
    .map_err(|error| format!("fragment shader module: {error}"))?;
    let pipeline_layout =
        unsafe { device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default(), None) }
            .map_err(|error| format!("pipeline layout: {error}"))?;
    let stages = [
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vert_module)
            .name(c"main"),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(frag_module)
            .name(c"main"),
    ];
    let binding = vk::VertexInputBindingDescription::default()
        .binding(0)
        .stride(0)
        .input_rate(vk::VertexInputRate::VERTEX);
    let attribute = vk::VertexInputAttributeDescription::default()
        .location(0)
        .binding(0)
        .format(vk::Format::R32G32B32A32_SFLOAT)
        .offset(0);
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(std::slice::from_ref(&binding))
        .vertex_attribute_descriptions(std::slice::from_ref(&attribute));
    let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::Viewport::default()
        .width(extent.width as f32)
        .height(extent.height as f32)
        .min_depth(0.0)
        .max_depth(1.0);
    let scissor = vk::Rect2D::default().extent(extent);
    let viewport_state = vk::PipelineViewportStateCreateInfo::default()
        .viewports(std::slice::from_ref(&viewport))
        .scissors(std::slice::from_ref(&scissor));
    let rasterization = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let blend_attachment = vk::PipelineColorBlendAttachmentState::default().color_write_mask(
        vk::ColorComponentFlags::R
            | vk::ColorComponentFlags::G
            | vk::ColorComponentFlags::B
            | vk::ColorComponentFlags::A,
    );
    let color_blend = vk::PipelineColorBlendStateCreateInfo::default()
        .attachments(std::slice::from_ref(&blend_attachment));
    let dynamic_states = [
        vk::DynamicState::VIEWPORT,
        vk::DynamicState::SCISSOR,
        vk::DynamicState::VERTEX_INPUT_BINDING_STRIDE,
    ];
    let dynamic_state =
        vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let pipeline_info = [vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&input_assembly)
        .viewport_state(&viewport_state)
        .rasterization_state(&rasterization)
        .multisample_state(&multisample)
        .color_blend_state(&color_blend)
        .dynamic_state(&dynamic_state)
        .layout(pipeline_layout)
        .render_pass(render_pass)
        .subpass(0)];
    let pipeline = unsafe {
        device.create_graphics_pipelines(vk::PipelineCache::null(), &pipeline_info, None)
    }
    .map_err(|(_, error)| format!("graphics pipeline: {error}"))?[0];
    let triangle_bytes: Vec<u8> = [
        -1.0f32, -1.0, 0.0, 1.0, 3.0, -1.0, 0.0, 1.0, -1.0, 3.0, 0.0, 1.0,
    ]
    .iter()
    .flat_map(|value| value.to_le_bytes())
    .collect();
    let index_bytes: Vec<u8> = [0u16, 1, 2]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let usage = vk::BufferUsageFlags::VERTEX_BUFFER
        | vk::BufferUsageFlags::INDEX_BUFFER
        | vk::BufferUsageFlags::INDIRECT_BUFFER;
    let (triangle, triangle_memory, triangle_address) = create_device_buffer(
        &instance,
        found.physical,
        &device,
        &triangle_bytes,
        usage,
        None,
    )?;
    let (index, index_memory, index_address) = create_device_buffer(
        &instance,
        found.physical,
        &device,
        &index_bytes,
        usage,
        None,
    )?;
    let mut draw_bytes = vec![0u8; 20];
    write_u32(&mut draw_bytes, 0, 3);
    write_u32(&mut draw_bytes, 4, 1);
    write_u32(&mut draw_bytes, 8, 0);
    write_u32(&mut draw_bytes, 12, 0);
    write_u32(&mut draw_bytes, 16, 0);
    let (draws, draws_memory, draws_address) =
        create_device_buffer(&instance, found.physical, &device, &draw_bytes, usage, None)?;
    let mut indirect_bytes = vec![0u8; 64];
    match mode {
        Mode::Ext => {
            write_u64(&mut indirect_bytes, 0, triangle_address);
            write_u32(&mut indirect_bytes, 8, triangle_bytes.len() as u32);
            write_u32(&mut indirect_bytes, 12, 16);
            write_u64(&mut indirect_bytes, 16, index_address);
            write_u32(&mut indirect_bytes, 24, index_bytes.len() as u32);
            write_u32(&mut indirect_bytes, 28, 0);
            write_u64(&mut indirect_bytes, 32, draws_address);
            write_u32(&mut indirect_bytes, 40, 20);
            write_u32(&mut indirect_bytes, 44, 1);
        }
        Mode::Nv => {
            write_u64(&mut indirect_bytes, 0, index_address);
            write_u32(&mut indirect_bytes, 8, index_bytes.len() as u32);
            write_u32(&mut indirect_bytes, 12, 0);
            write_u64(&mut indirect_bytes, 16, triangle_address);
            write_u32(&mut indirect_bytes, 24, triangle_bytes.len() as u32);
            write_u32(&mut indirect_bytes, 28, 16);
            write_u32(&mut indirect_bytes, 32, 3);
            write_u32(&mut indirect_bytes, 36, 1);
            write_u32(&mut indirect_bytes, 40, 0);
            write_u32(&mut indirect_bytes, 44, 0);
            write_u32(&mut indirect_bytes, 48, 0);
        }
    }
    let (indirect, indirect_memory, indirect_address) = create_device_buffer(
        &instance,
        found.physical,
        &device,
        &indirect_bytes,
        usage,
        None,
    )?;
    let preprocess;
    let preprocess_memory;
    let prepared = match mode {
        Mode::Ext => {
            let vertex_token = ExtVertexBufferToken { binding: 0 };
            let index_token = ExtIndexBufferToken { mode: 1 };
            let tokens = [
                ExtLayoutToken {
                    s_type: EXT_LAYOUT_TOKEN,
                    p_next: std::ptr::null(),
                    kind: 4,
                    data: ExtTokenData {
                        vertex: &vertex_token,
                    },
                    offset: 0,
                },
                ExtLayoutToken {
                    s_type: EXT_LAYOUT_TOKEN,
                    p_next: std::ptr::null(),
                    kind: 3,
                    data: ExtTokenData {
                        index: &index_token,
                    },
                    offset: 16,
                },
                ExtLayoutToken {
                    s_type: EXT_LAYOUT_TOKEN,
                    p_next: std::ptr::null(),
                    kind: 7,
                    data: ExtTokenData {
                        vertex: std::ptr::null(),
                    },
                    offset: 32,
                },
            ];
            let layout_create = ExtLayoutCreateInfo {
                s_type: EXT_LAYOUT_CREATE_INFO,
                p_next: std::ptr::null(),
                flags: 0,
                shader_stages: (vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
                    .as_raw(),
                indirect_stride: 48,
                pipeline_layout: pipeline_layout.as_raw(),
                token_count: tokens.len() as u32,
                p_tokens: tokens.as_ptr(),
            };
            let create_layout: FnCreateLayout = load_proc(
                &instance,
                device.handle(),
                c"vkCreateIndirectCommandsLayoutEXT",
            )?;
            let destroy_layout: FnDestroyLayout = load_proc(
                &instance,
                device.handle(),
                c"vkDestroyIndirectCommandsLayoutEXT",
            )?;
            let get_requirements: FnGetRequirements = load_proc(
                &instance,
                device.handle(),
                c"vkGetGeneratedCommandsMemoryRequirementsEXT",
            )?;
            let execute: FnExecute = load_proc(
                &instance,
                device.handle(),
                c"vkCmdExecuteGeneratedCommandsEXT",
            )?;
            let mut layout = 0u64;
            let result = unsafe {
                create_layout(
                    device.handle().as_raw(),
                    &layout_create,
                    std::ptr::null(),
                    &mut layout,
                )
            };
            if result != vk::Result::SUCCESS.as_raw() {
                return Err(format!("vkCreateIndirectCommandsLayoutEXT: {result}"));
            }
            let requirement_info = ExtMemoryRequirementsInfo {
                s_type: EXT_MEMORY_REQUIREMENTS_INFO,
                p_next: std::ptr::null(),
                execution_set: 0,
                layout,
                max_sequence_count: 1,
                max_draw_count: 1,
            };
            let mut requirements = ExtMemoryRequirements2 {
                s_type: MEMORY_REQUIREMENTS_2,
                p_next: std::ptr::null_mut(),
                memory_requirements: vk::MemoryRequirements::default(),
            };
            unsafe {
                get_requirements(
                    device.handle().as_raw(),
                    &requirement_info,
                    &mut requirements,
                )
            };
            let preprocess_size = requirements
                .memory_requirements
                .size
                .max(requirements.memory_requirements.alignment)
                .max(16);
            let preprocess_bytes = vec![0u8; preprocess_size as usize];
            let preprocess_usage = vk::BufferUsageFlags::TRANSFER_SRC;
            let (buffer, memory, preprocess_address) = create_device_buffer(
                &instance,
                found.physical,
                &device,
                &preprocess_bytes,
                preprocess_usage,
                Some(u64::from(PREPROCESS_BUFFER_USAGE)),
            )?;
            preprocess = buffer;
            preprocess_memory = memory;
            Prepared::Ext {
                layout,
                indirect_address,
                indirect_size: indirect_bytes.len() as u64,
                preprocess_address,
                preprocess_size,
                destroy: destroy_layout,
                execute,
            }
        }
        Mode::Nv => {
            let tokens = [
                vk::IndirectCommandsLayoutTokenNV::default()
                    .token_type(vk::IndirectCommandsTokenTypeNV::INDEX_BUFFER)
                    .stream(0)
                    .offset(0),
                vk::IndirectCommandsLayoutTokenNV::default()
                    .token_type(vk::IndirectCommandsTokenTypeNV::VERTEX_BUFFER)
                    .stream(0)
                    .offset(16)
                    .vertex_binding_unit(0)
                    .vertex_dynamic_stride(true),
                vk::IndirectCommandsLayoutTokenNV::default()
                    .token_type(vk::IndirectCommandsTokenTypeNV::DRAW_INDEXED)
                    .stream(0)
                    .offset(32),
            ];
            let layout_create = vk::IndirectCommandsLayoutCreateInfoNV::default()
                .flags(vk::IndirectCommandsLayoutUsageFlagsNV::EXPLICIT_PREPROCESS)
                .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                .tokens(&tokens)
                .stream_strides(&[64]);
            let create_layout: FnCreateLayoutNv = load_proc(
                &instance,
                device.handle(),
                c"vkCreateIndirectCommandsLayoutNV",
            )?;
            let destroy_layout: FnDestroyLayoutNv = load_proc(
                &instance,
                device.handle(),
                c"vkDestroyIndirectCommandsLayoutNV",
            )?;
            let get_requirements: FnGetRequirementsNv = load_proc(
                &instance,
                device.handle(),
                c"vkGetGeneratedCommandsMemoryRequirementsNV",
            )?;
            let preprocess_commands: FnCmdPreprocessNv = load_proc(
                &instance,
                device.handle(),
                c"vkCmdPreprocessGeneratedCommandsNV",
            )?;
            let execute: FnExecuteNv = load_proc(
                &instance,
                device.handle(),
                c"vkCmdExecuteGeneratedCommandsNV",
            )?;
            let mut layout = vk::IndirectCommandsLayoutNV::null();
            let result = unsafe {
                create_layout(
                    device.handle().as_raw(),
                    &layout_create,
                    std::ptr::null(),
                    &mut layout,
                )
            };
            if result != vk::Result::SUCCESS.as_raw() {
                return Err(format!("vkCreateIndirectCommandsLayoutNV: {result}"));
            }
            let requirement_info = vk::GeneratedCommandsMemoryRequirementsInfoNV::default()
                .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                .pipeline(pipeline)
                .indirect_commands_layout(layout)
                .max_sequences_count(1);
            let mut requirements = ExtMemoryRequirements2 {
                s_type: MEMORY_REQUIREMENTS_2,
                p_next: std::ptr::null_mut(),
                memory_requirements: vk::MemoryRequirements::default(),
            };
            unsafe {
                get_requirements(
                    device.handle().as_raw(),
                    &requirement_info,
                    &mut requirements,
                )
            };
            let preprocess_size = requirements
                .memory_requirements
                .size
                .max(requirements.memory_requirements.alignment)
                .max(16);
            let preprocess_bytes = vec![0u8; preprocess_size as usize];
            let preprocess_usage =
                vk::BufferUsageFlags::INDIRECT_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC;
            let (buffer, memory, _) = create_device_buffer(
                &instance,
                found.physical,
                &device,
                &preprocess_bytes,
                preprocess_usage,
                None,
            )?;
            preprocess = buffer;
            preprocess_memory = memory;
            Prepared::Nv {
                layout,
                stream: indirect,
                preprocess: buffer,
                preprocess_size,
                destroy: destroy_layout,
                preprocess_commands,
                execute,
            }
        }
    };
    let pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(found.queue_family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
            None,
        )
    }
    .map_err(|error| format!("command pool: {error}"))?;
    let command = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(pool)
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
                .reset_command_pool(pool, vk::CommandPoolResetFlags::empty())
                .map_err(|error| format!("reset pool: {error}"))?;
            device
                .begin_command_buffer(
                    command,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("begin command buffer: {error}"))?;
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
            if let Prepared::Nv {
                layout,
                stream,
                preprocess,
                preprocess_size,
                preprocess_commands,
                ..
            } = &prepared
            {
                let streams = [vk::IndirectCommandsStreamNV::default()
                    .buffer(*stream)
                    .offset(0)];
                let generated = vk::GeneratedCommandsInfoNV::default()
                    .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                    .pipeline(pipeline)
                    .indirect_commands_layout(*layout)
                    .streams(&streams)
                    .sequences_count(1)
                    .preprocess_buffer(*preprocess)
                    .preprocess_offset(0)
                    .preprocess_size(*preprocess_size);
                preprocess_commands(command, &generated);
                device.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::from_raw(COMMAND_PREPROCESS_STAGE),
                    vk::PipelineStageFlags::DRAW_INDIRECT,
                    vk::DependencyFlags::empty(),
                    &[vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::from_raw(COMMAND_PREPROCESS_WRITE))
                        .dst_access_mask(vk::AccessFlags::INDIRECT_COMMAND_READ)],
                    &[],
                    &[],
                );
            }
            device.cmd_begin_render_pass(command, &begin, vk::SubpassContents::INLINE);
            device.cmd_set_viewport(command, 0, &[viewport]);
            device.cmd_set_scissor(command, 0, &[scissor]);
            device.cmd_bind_pipeline(command, vk::PipelineBindPoint::GRAPHICS, pipeline);
            match &prepared {
                Prepared::Ext {
                    layout,
                    indirect_address,
                    indirect_size,
                    preprocess_address,
                    preprocess_size,
                    execute,
                    ..
                } => {
                    let mut pipeline_info = ExtPipelineInfo {
                        s_type: EXT_PIPELINE_INFO,
                        p_next: std::ptr::null_mut(),
                        pipeline: pipeline.as_raw(),
                    };
                    let generated = ExtGeneratedInfo {
                        s_type: EXT_GENERATED_INFO,
                        p_next: (&mut pipeline_info as *mut ExtPipelineInfo).cast(),
                        shader_stages: (vk::ShaderStageFlags::VERTEX
                            | vk::ShaderStageFlags::FRAGMENT)
                            .as_raw(),
                        execution_set: 0,
                        layout: *layout,
                        indirect_address: *indirect_address,
                        indirect_address_size: *indirect_size,
                        preprocess_address: *preprocess_address,
                        preprocess_size: *preprocess_size,
                        max_sequence_count: 1,
                        sequence_count_address: 0,
                        max_draw_count: 1,
                    };
                    execute(command, 0, &generated);
                }
                Prepared::Nv {
                    layout,
                    stream,
                    preprocess,
                    preprocess_size,
                    execute,
                    ..
                } => {
                    let streams = [vk::IndirectCommandsStreamNV::default()
                        .buffer(*stream)
                        .offset(0)];
                    let generated = vk::GeneratedCommandsInfoNV::default()
                        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                        .pipeline(pipeline)
                        .indirect_commands_layout(*layout)
                        .streams(&streams)
                        .sequences_count(1)
                        .preprocess_buffer(*preprocess)
                        .preprocess_offset(0)
                        .preprocess_size(*preprocess_size);
                    execute(command, vk::TRUE, &generated);
                }
            }
            device.cmd_end_render_pass(command);
            device
                .end_command_buffer(command)
                .map_err(|error| format!("end command buffer: {error}"))?;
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
        match prepared {
            Prepared::Ext {
                layout, destroy, ..
            } => destroy(device.handle().as_raw(), layout, std::ptr::null()),
            Prepared::Nv {
                layout, destroy, ..
            } => destroy(device.handle().as_raw(), layout, std::ptr::null()),
        }
        device.destroy_semaphore(acquire, None);
        device.destroy_semaphore(rendered, None);
        device.destroy_command_pool(pool, None);
        for framebuffer in framebuffers {
            device.destroy_framebuffer(framebuffer, None);
        }
        device.destroy_render_pass(render_pass, None);
        device.destroy_pipeline(pipeline, None);
        device.destroy_pipeline_layout(pipeline_layout, None);
        device.destroy_shader_module(frag_module, None);
        device.destroy_shader_module(vert_module, None);
        for view in views {
            device.destroy_image_view(view, None);
        }
        swapchain_device.destroy_swapchain(swapchain, None);
        for memory in [
            triangle_memory,
            index_memory,
            draws_memory,
            indirect_memory,
            preprocess_memory,
        ] {
            device.free_memory(memory, None);
        }
        for buffer in [triangle, index, draws, indirect, preprocess] {
            device.destroy_buffer(buffer, None);
        }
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
