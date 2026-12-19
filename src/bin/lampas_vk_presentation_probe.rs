#![cfg(target_os = "windows")]

use std::ffi::{CStr, CString, c_void};
use std::path::PathBuf;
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

const COMPUTE_OCCUPANCY_FEATURES_NV: i32 = 1_000_645_001;
const PRESENT_ID_FEATURES_KHR: i32 = 1_000_294_001;
const PRESENT_ID_2_FEATURES_KHR: i32 = 1_000_479_002;
const COMPUTE_OCCUPANCY_PARAMETERS_NV: i32 = 1_000_645_000;
const LATENCY_SLEEP_MODE_INFO_NV: i32 = 1_000_505_000;
const SET_LATENCY_MARKER_INFO_NV: i32 = 1_000_505_002;
const GET_LATENCY_MARKER_INFO_NV: i32 = 1_000_505_003;
const LATENCY_TIMINGS_FRAME_REPORT_NV: i32 = 1_000_505_004;
const OUT_OF_BAND_QUEUE_TYPE_INFO_NV: i32 = 1_000_505_006;
const SWAPCHAIN_LATENCY_CREATE_INFO_NV: i32 = 1_000_505_007;

#[repr(C)]
struct ComputeOccupancyFeatures {
    s_type: i32,
    p_next: *mut c_void,
    compute_occupancy_priority: u32,
}

#[repr(C)]
struct PresentIdFeatures {
    s_type: i32,
    p_next: *mut c_void,
    present_id: u32,
}

#[repr(C)]
struct PresentId2Features {
    s_type: i32,
    p_next: *mut c_void,
    present_id2: u32,
}

#[repr(C)]
struct ComputeOccupancyParameters {
    s_type: i32,
    p_next: *const c_void,
    occupancy_priority: f32,
    occupancy_throttling: f32,
}

#[repr(C)]
struct LatencySleepModeInfo {
    s_type: i32,
    p_next: *const c_void,
    low_latency_mode: u32,
    low_latency_boost: u32,
    minimum_interval_us: u32,
}

#[repr(C)]
struct SetLatencyMarkerInfo {
    s_type: i32,
    p_next: *const c_void,
    present_id: u64,
    marker: u32,
}

#[repr(C)]
struct LatencyTimingsFrameReport {
    s_type: i32,
    p_next: *mut c_void,
    present_id: u64,
    input_sample_time_us: u64,
    sim_start_time_us: u64,
    sim_end_time_us: u64,
    render_submit_start_time_us: u64,
    render_submit_end_time_us: u64,
    present_start_time_us: u64,
    present_end_time_us: u64,
    driver_start_time_us: u64,
    driver_end_time_us: u64,
    os_render_queue_start_time_us: u64,
    os_render_queue_end_time_us: u64,
    gpu_render_start_time_us: u64,
    gpu_render_end_time_us: u64,
}

#[repr(C)]
struct GetLatencyMarkerInfo {
    s_type: i32,
    p_next: *const c_void,
    timing_count: u32,
    p_timings: *mut LatencyTimingsFrameReport,
}

#[repr(C)]
struct OutOfBandQueueTypeInfo {
    s_type: i32,
    p_next: *const c_void,
    queue_type: u32,
}

#[repr(C)]
struct SwapchainLatencyCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    latency_mode_enable: u32,
}

type SetLatencySleepModeFn = unsafe extern "system" fn(
    vk::Device,
    vk::SwapchainKHR,
    *const LatencySleepModeInfo,
) -> vk::Result;
type SetLatencyMarkerFn =
    unsafe extern "system" fn(vk::Device, vk::SwapchainKHR, *const SetLatencyMarkerInfo);
type GetLatencyTimingsFn =
    unsafe extern "system" fn(vk::Device, vk::SwapchainKHR, *mut GetLatencyMarkerInfo);
type QueueNotifyOutOfBandFn = unsafe extern "system" fn(vk::Queue, *const OutOfBandQueueTypeInfo);
type SetComputeOccupancyPriorityFn =
    unsafe extern "system" fn(vk::CommandBuffer, *const ComputeOccupancyParameters);

const _: () = {
    assert!(std::mem::size_of::<ComputeOccupancyParameters>() == 24);
    assert!(std::mem::size_of::<LatencySleepModeInfo>() == 32);
    assert!(std::mem::size_of::<SetLatencyMarkerInfo>() == 32);
    assert!(std::mem::size_of::<LatencyTimingsFrameReport>() == 128);
    assert!(std::mem::size_of::<GetLatencyMarkerInfo>() == 32);
    assert!(std::mem::size_of::<OutOfBandQueueTypeInfo>() == 24);
    assert!(std::mem::size_of::<SwapchainLatencyCreateInfo>() == 24);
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
            let class_name = wide("lampas-vk-presentation-probe");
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
            let title = wide("lampas vk presentation probe");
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

fn extension_names(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Result<Vec<CString>, String> {
    let properties = unsafe { instance.enumerate_device_extension_properties(physical) }
        .map_err(|error| format!("device extensions: {error}"))?;
    Ok(properties
        .into_iter()
        .map(|property| unsafe { CStr::from_ptr(property.extension_name.as_ptr()) }.to_owned())
        .collect())
}

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
    present_id2: bool,
    present_id: bool,
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        let extensions = extension_names(instance, physical)?;
        let has = |name: &str| {
            extensions
                .iter()
                .any(|entry| entry.as_c_str().to_bytes() == name.as_bytes())
        };
        if !has("VK_NV_compute_occupancy_priority") || !has("VK_NV_low_latency2") {
            continue;
        }
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        let Some((queue_family, _)) = families.iter().enumerate().find(|(index, family)| {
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
        let present_id2 = has("VK_KHR_present_id2");
        let present_id = !present_id2 && has("VK_KHR_present_id");
        let mut occupancy = ComputeOccupancyFeatures {
            s_type: COMPUTE_OCCUPANCY_FEATURES_NV,
            p_next: std::ptr::null_mut(),
            compute_occupancy_priority: 0,
        };
        let mut present_id_features = PresentIdFeatures {
            s_type: PRESENT_ID_FEATURES_KHR,
            p_next: std::ptr::null_mut(),
            present_id: 0,
        };
        let mut present_id2_features = PresentId2Features {
            s_type: PRESENT_ID_2_FEATURES_KHR,
            p_next: std::ptr::null_mut(),
            present_id2: 0,
        };
        let mut timeline =
            vk::PhysicalDeviceTimelineSemaphoreFeatures::default().timeline_semaphore(false);
        occupancy.p_next =
            (&mut timeline as *mut vk::PhysicalDeviceTimelineSemaphoreFeatures<'_>).cast();
        let mut features = vk::PhysicalDeviceFeatures2 {
            p_next: (&mut occupancy as *mut ComputeOccupancyFeatures).cast(),
            ..Default::default()
        };
        let (present_id_ok, present_id2_ok) = if present_id2 {
            timeline.p_next = (&mut present_id2_features as *mut PresentId2Features).cast();
            unsafe { instance.get_physical_device_features2(physical, &mut features) };
            (false, present_id2_features.present_id2 != 0)
        } else if present_id {
            timeline.p_next = (&mut present_id_features as *mut PresentIdFeatures).cast();
            unsafe { instance.get_physical_device_features2(physical, &mut features) };
            (present_id_features.present_id != 0, false)
        } else {
            unsafe { instance.get_physical_device_features2(physical, &mut features) };
            (false, false)
        };
        if occupancy.compute_occupancy_priority == 0
            || timeline.timeline_semaphore == 0
            || (!present_id_ok && !present_id2_ok)
        {
            continue;
        }
        return Ok(Found {
            physical,
            queue_family: queue_family as u32,
            present_id2: present_id2_ok,
            present_id: present_id_ok,
        });
    }
    Err("presentation unsupported: no physical device supports compute occupancy priority and low latency 2".to_owned())
}

fn load<T: Copy>(instance: &ash::Instance, device: vk::Device, name: &CStr) -> Result<T, String> {
    let pointer = unsafe { instance.get_device_proc_addr(device, name.as_ptr()) }
        .ok_or_else(|| format!("{} is unavailable", name.to_string_lossy()))?;
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}

fn read_shader() -> Result<Vec<u32>, String> {
    let path = std::env::var_os("LAMPAS_PROBE_SHADER")
        .map(PathBuf::from)
        .ok_or_else(|| "presentation unsupported: LAMPAS_PROBE_SHADER is not set".to_owned())?;
    let bytes =
        std::fs::read(&path).map_err(|error| format!("read shader {}: {error}", path.display()))?;
    if bytes.len() % 4 != 0 {
        return Err("shader length is not a multiple of four bytes".to_owned());
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect())
}

fn run() -> Result<(), String> {
    let shader = read_shader()?;
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-presentation-probe")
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
    let mut device_extensions = Vec::new();
    device_extensions.push(ash::khr::swapchain::NAME.to_owned());
    device_extensions.push(CString::new("VK_NV_compute_occupancy_priority").unwrap());
    device_extensions.push(CString::new("VK_NV_low_latency2").unwrap());
    if found.present_id2 {
        device_extensions.push(CString::new("VK_KHR_present_id2").unwrap());
    }
    if found.present_id {
        device_extensions.push(CString::new("VK_KHR_present_id").unwrap());
    }
    let priorities = [1.0f32];
    let queue_create = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities)];
    let mut occupancy = ComputeOccupancyFeatures {
        s_type: COMPUTE_OCCUPANCY_FEATURES_NV,
        p_next: std::ptr::null_mut(),
        compute_occupancy_priority: 1,
    };
    let mut present_id_features = PresentIdFeatures {
        s_type: PRESENT_ID_FEATURES_KHR,
        p_next: std::ptr::null_mut(),
        present_id: u32::from(found.present_id),
    };
    let mut present_id2_features = PresentId2Features {
        s_type: PRESENT_ID_2_FEATURES_KHR,
        p_next: std::ptr::null_mut(),
        present_id2: u32::from(found.present_id2),
    };
    let mut timeline =
        vk::PhysicalDeviceTimelineSemaphoreFeatures::default().timeline_semaphore(true);
    if found.present_id2 {
        timeline.p_next = (&mut present_id2_features as *mut PresentId2Features).cast();
    } else if found.present_id {
        timeline.p_next = (&mut present_id_features as *mut PresentIdFeatures).cast();
    }
    occupancy.p_next =
        (&mut timeline as *mut vk::PhysicalDeviceTimelineSemaphoreFeatures<'_>).cast();
    let extension_pointers: Vec<*const i8> = device_extensions
        .iter()
        .map(|extension| extension.as_ptr())
        .collect();
    let mut features2 = vk::PhysicalDeviceFeatures2 {
        p_next: (&mut occupancy as *mut ComputeOccupancyFeatures).cast(),
        ..Default::default()
    };
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&extension_pointers);
    device_create.p_next = (&mut features2 as *mut vk::PhysicalDeviceFeatures2<'_>).cast();
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let set_latency_sleep_mode: SetLatencySleepModeFn =
        load(&instance, device.handle(), c"vkSetLatencySleepModeNV")?;
    let set_latency_marker: SetLatencyMarkerFn =
        load(&instance, device.handle(), c"vkSetLatencyMarkerNV")?;
    let get_latency_timings: GetLatencyTimingsFn =
        load(&instance, device.handle(), c"vkGetLatencyTimingsNV")?;
    let queue_notify_out_of_band: Option<QueueNotifyOutOfBandFn> =
        load(&instance, device.handle(), c"vkQueueNotifyOutOfBandNV").ok();
    let set_compute_occupancy_priority: SetComputeOccupancyPriorityFn = load(
        &instance,
        device.handle(),
        c"vkCmdSetComputeOccupancyPriorityNV",
    )?;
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
    let mut latency_create = SwapchainLatencyCreateInfo {
        s_type: SWAPCHAIN_LATENCY_CREATE_INFO_NV,
        p_next: std::ptr::null(),
        latency_mode_enable: 1,
    };
    let mut swapchain_create = vk::SwapchainCreateInfoKHR::default()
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
    swapchain_create.p_next = (&mut latency_create as *mut SwapchainLatencyCreateInfo).cast();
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
    let shader_module = unsafe {
        let create = vk::ShaderModuleCreateInfo::default().code(&shader);
        device
            .create_shader_module(&create, None)
            .map_err(|error| format!("shader module: {error}"))?
    };
    let entry_name = CString::new("main").unwrap();
    let stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(shader_module)
        .name(&entry_name);
    let binding = vk::DescriptorSetLayoutBinding::default()
        .binding(0)
        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
        .descriptor_count(1)
        .stage_flags(vk::ShaderStageFlags::COMPUTE);
    let set_layout = unsafe {
        device
            .create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default()
                    .bindings(std::slice::from_ref(&binding)),
                None,
            )
            .map_err(|error| format!("descriptor set layout: {error}"))?
    };
    let pipeline_layout = unsafe {
        device
            .create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(std::slice::from_ref(&set_layout)),
                None,
            )
            .map_err(|error| format!("pipeline layout: {error}"))?
    };
    let compute_create = vk::ComputePipelineCreateInfo::default()
        .stage(stage)
        .layout(pipeline_layout);
    let pipeline = unsafe {
        device
            .create_compute_pipelines(vk::PipelineCache::null(), &[compute_create], None)
            .map_err(|(_, error)| format!("compute pipeline: {error}"))?[0]
    };
    let buffer_create = vk::BufferCreateInfo::default()
        .size(16)
        .usage(
            vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::TRANSFER_SRC
                | vk::BufferUsageFlags::TRANSFER_DST,
        )
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = unsafe { device.create_buffer(&buffer_create, None) }
        .map_err(|error| format!("storage buffer: {error}"))?;
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let memory_properties =
        unsafe { instance.get_physical_device_memory_properties(found.physical) };
    let memory_type = (0..memory_properties.memory_type_count)
        .find(|index| {
            requirements.memory_type_bits & (1 << index) != 0
                && memory_properties.memory_types[*index as usize]
                    .property_flags
                    .contains(
                        vk::MemoryPropertyFlags::HOST_VISIBLE
                            | vk::MemoryPropertyFlags::HOST_COHERENT,
                    )
        })
        .ok_or_else(|| "no host visible memory for storage buffer".to_owned())?;
    let memory = unsafe {
        device
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(memory_type),
                None,
            )
            .map_err(|error| format!("storage memory: {error}"))?
    };
    unsafe { device.bind_buffer_memory(buffer, memory, 0) }
        .map_err(|error| format!("bind storage buffer: {error}"))?;
    let pool = unsafe {
        device
            .create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(1)
                    .pool_sizes(&[vk::DescriptorPoolSize {
                        ty: vk::DescriptorType::STORAGE_BUFFER,
                        descriptor_count: 1,
                    }]),
                None,
            )
            .map_err(|error| format!("descriptor pool: {error}"))?
    };
    let descriptor_set = unsafe {
        device
            .allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(pool)
                    .set_layouts(std::slice::from_ref(&set_layout)),
            )
            .map_err(|error| format!("descriptor set: {error}"))?[0]
    };
    let buffer_info = vk::DescriptorBufferInfo::default()
        .buffer(buffer)
        .offset(0)
        .range(vk::WHOLE_SIZE);
    let write = vk::WriteDescriptorSet::default()
        .dst_set(descriptor_set)
        .dst_binding(0)
        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
        .buffer_info(std::slice::from_ref(&buffer_info));
    unsafe { device.update_descriptor_sets(std::slice::from_ref(&write), &[]) };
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
        let sleep_mode = LatencySleepModeInfo {
            s_type: LATENCY_SLEEP_MODE_INFO_NV,
            p_next: std::ptr::null(),
            low_latency_mode: 1,
            low_latency_boost: 0,
            minimum_interval_us: 1000,
        };
        let result = unsafe { set_latency_sleep_mode(device.handle(), swapchain, &sleep_mode) };
        if result != vk::Result::SUCCESS {
            return Err(format!("vkSetLatencySleepModeNV: {result:?}"));
        }
        for marker in [0u32, 2] {
            let info = SetLatencyMarkerInfo {
                s_type: SET_LATENCY_MARKER_INFO_NV,
                p_next: std::ptr::null(),
                present_id: u64::from(frames) + 1,
                marker,
            };
            unsafe { set_latency_marker(device.handle(), swapchain, &info) };
        }
        let mut reports = Vec::new();
        let count = 8u32;
        reports.resize_with(count as usize, || LatencyTimingsFrameReport {
            s_type: LATENCY_TIMINGS_FRAME_REPORT_NV,
            p_next: std::ptr::null_mut(),
            present_id: 0,
            input_sample_time_us: 0,
            sim_start_time_us: 0,
            sim_end_time_us: 0,
            render_submit_start_time_us: 0,
            render_submit_end_time_us: 0,
            present_start_time_us: 0,
            present_end_time_us: 0,
            driver_start_time_us: 0,
            driver_end_time_us: 0,
            os_render_queue_start_time_us: 0,
            os_render_queue_end_time_us: 0,
            gpu_render_start_time_us: 0,
            gpu_render_end_time_us: 0,
        });
        let mut marker_info = GetLatencyMarkerInfo {
            s_type: GET_LATENCY_MARKER_INFO_NV,
            p_next: std::ptr::null(),
            timing_count: count,
            p_timings: reports.as_mut_ptr(),
        };
        unsafe { get_latency_timings(device.handle(), swapchain, &mut marker_info) };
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
        let parameters = ComputeOccupancyParameters {
            s_type: COMPUTE_OCCUPANCY_PARAMETERS_NV,
            p_next: std::ptr::null(),
            occupancy_priority: 0.75,
            occupancy_throttling: 0.25,
        };
        unsafe {
            device
                .begin_command_buffer(
                    command_buffer,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("begin command buffer: {error}"))?;
            set_compute_occupancy_priority(command_buffer, &parameters);
            device.cmd_bind_pipeline(command_buffer, vk::PipelineBindPoint::COMPUTE, pipeline);
            device.cmd_bind_descriptor_sets(
                command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                pipeline_layout,
                0,
                std::slice::from_ref(&descriptor_set),
                &[],
            );
            device.cmd_dispatch(command_buffer, 4, 1, 1);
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
            device.cmd_begin_render_pass(command_buffer, &pass_begin, vk::SubpassContents::INLINE);
            device.cmd_end_render_pass(command_buffer);
            device
                .end_command_buffer(command_buffer)
                .map_err(|error| format!("end command buffer: {error}"))?;
        }
        let marker = SetLatencyMarkerInfo {
            s_type: SET_LATENCY_MARKER_INFO_NV,
            p_next: std::ptr::null(),
            present_id: u64::from(frames) + 1,
            marker: 3,
        };
        unsafe { set_latency_marker(device.handle(), swapchain, &marker) };
        let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
            | vk::PipelineStageFlags::COMPUTE_SHADER];
        let submit = vk::SubmitInfo::default()
            .wait_semaphores(std::slice::from_ref(&acquire_semaphore))
            .wait_dst_stage_mask(&wait_stages)
            .command_buffers(std::slice::from_ref(&command_buffer))
            .signal_semaphores(std::slice::from_ref(&render_semaphore));
        unsafe { device.queue_submit(queue, &[submit], vk::Fence::null()) }
            .map_err(|error| format!("submit: {error}"))?;
        let marker = SetLatencyMarkerInfo {
            s_type: SET_LATENCY_MARKER_INFO_NV,
            p_next: std::ptr::null(),
            present_id: u64::from(frames) + 1,
            marker: 4,
        };
        unsafe { set_latency_marker(device.handle(), swapchain, &marker) };
        if let Some(notify) = queue_notify_out_of_band {
            let info = OutOfBandQueueTypeInfo {
                s_type: OUT_OF_BAND_QUEUE_TYPE_INFO_NV,
                p_next: std::ptr::null(),
                queue_type: 1,
            };
            unsafe { notify(queue, &info) };
        }
        let present = vk::PresentInfoKHR::default()
            .wait_semaphores(std::slice::from_ref(&render_semaphore))
            .swapchains(std::slice::from_ref(&swapchain))
            .image_indices(std::slice::from_ref(&image_index));
        match unsafe { swapchain_device.queue_present(queue, &present) } {
            Ok(_) | Err(vk::Result::SUBOPTIMAL_KHR) => {}
            Err(error) => return Err(format!("present: {error}")),
        }
        let marker = SetLatencyMarkerInfo {
            s_type: SET_LATENCY_MARKER_INFO_NV,
            p_next: std::ptr::null(),
            present_id: u64::from(frames) + 1,
            marker: 5,
        };
        unsafe { set_latency_marker(device.handle(), swapchain, &marker) };
        unsafe { device.queue_wait_idle(queue) }.map_err(|error| format!("queue idle: {error}"))?;
        let mut reports = Vec::new();
        reports.resize_with(8, || LatencyTimingsFrameReport {
            s_type: LATENCY_TIMINGS_FRAME_REPORT_NV,
            p_next: std::ptr::null_mut(),
            present_id: 0,
            input_sample_time_us: 0,
            sim_start_time_us: 0,
            sim_end_time_us: 0,
            render_submit_start_time_us: 0,
            render_submit_end_time_us: 0,
            present_start_time_us: 0,
            present_end_time_us: 0,
            driver_start_time_us: 0,
            driver_end_time_us: 0,
            os_render_queue_start_time_us: 0,
            os_render_queue_end_time_us: 0,
            gpu_render_start_time_us: 0,
            gpu_render_end_time_us: 0,
        });
        let mut marker_info = GetLatencyMarkerInfo {
            s_type: GET_LATENCY_MARKER_INFO_NV,
            p_next: std::ptr::null(),
            timing_count: 8,
            p_timings: reports.as_mut_ptr(),
        };
        unsafe { get_latency_timings(device.handle(), swapchain, &mut marker_info) };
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
