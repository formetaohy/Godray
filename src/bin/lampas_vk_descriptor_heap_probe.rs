#![cfg(target_os = "windows")]

use std::ffi::c_void;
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

const DESCRIPTOR_HEAP_EXTENSION: &std::ffi::CStr = c"VK_EXT_descriptor_heap";
const UNTYPED_POINTERS_EXTENSION: &std::ffi::CStr = c"VK_KHR_shader_untyped_pointers";
const RESOURCE_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_002;
const BIND_HEAP_INFO_EXT: i32 = 1_000_135_003;
const DESCRIPTOR_HEAP_FEATURES_EXT: i32 = 1_000_135_009;
const DESCRIPTOR_HEAP_PROPERTIES_EXT: i32 = 1_000_135_008;
const UNTYPED_POINTERS_FEATURES_KHR: i32 = 1_000_387_000;
const BUFFER_USAGE_DESCRIPTOR_HEAP_BIT_EXT: u32 = 1 << 28;
const PIPELINE_CREATE_2_DESCRIPTOR_HEAP_BIT_EXT: u64 = 1 << 36;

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
            let class_name = wide("lampas-vk-descriptor-heap-probe");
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
            let title = wide("lampas vk descriptor heap probe");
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

#[repr(C)]
#[derive(Clone, Copy)]
struct DeviceAddressRangeRaw {
    address: u64,
    size: u64,
}

#[repr(C)]
struct HostAddressRangeRaw {
    address: *mut c_void,
    size: usize,
}

#[repr(C)]
struct ResourceDescriptorInfoRaw {
    s_type: i32,
    p_next: *const c_void,
    descriptor_type: i32,
    data: *const c_void,
}

#[repr(C)]
struct BindHeapInfoRaw {
    s_type: i32,
    p_next: *const c_void,
    heap_range: DeviceAddressRangeRaw,
    reserved_range_offset: u64,
    reserved_range_size: u64,
}

#[repr(C)]
struct DescriptorHeapFeaturesRaw {
    s_type: i32,
    p_next: *mut c_void,
    descriptor_heap: u32,
    descriptor_heap_capture_replay: u32,
}

#[repr(C)]
struct UntypedPointersFeaturesRaw {
    s_type: i32,
    p_next: *mut c_void,
    shader_untyped_pointers: u32,
}

#[repr(C)]
struct BufferDeviceAddressFeaturesRaw {
    s_type: i32,
    p_next: *mut c_void,
    buffer_device_address: u32,
    buffer_device_address_capture_replay: u32,
    buffer_device_address_multi_device: u32,
}

#[repr(C)]
#[derive(Default)]
struct DescriptorHeapPropertiesRaw {
    s_type: i32,
    p_next: *mut c_void,
    sampler_heap_alignment: u64,
    resource_heap_alignment: u64,
    max_sampler_heap_size: u64,
    max_resource_heap_size: u64,
    min_sampler_heap_reserved_range: u64,
    min_sampler_heap_reserved_range_with_embedded: u64,
    min_resource_heap_reserved_range: u64,
    sampler_descriptor_size: u64,
    image_descriptor_size: u64,
    buffer_descriptor_size: u64,
    sampler_descriptor_alignment: u64,
    image_descriptor_alignment: u64,
    buffer_descriptor_alignment: u64,
    max_push_data_size: u64,
    image_capture_replay_opaque_data_size: usize,
    max_descriptor_heap_embedded_samplers: u32,
    sampler_ycbcr_conversion_count: u32,
    sparse_descriptor_heaps: u32,
    protected_descriptor_heaps: u32,
}

type WriteResourceDescriptors = unsafe extern "system" fn(
    vk::Device,
    u32,
    *const ResourceDescriptorInfoRaw,
    *const HostAddressRangeRaw,
) -> vk::Result;
type CmdBindHeap = unsafe extern "system" fn(vk::CommandBuffer, *const BindHeapInfoRaw);

fn inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
    words.extend_from_slice(operands);
    words
}

fn pack_string(text: &str) -> Vec<u32> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect()
}

fn untyped_heap_shader() -> Vec<u32> {
    const CAPABILITY: u32 = 17;
    const EXTENSION: u32 = 10;
    const MEMORY_MODEL: u32 = 14;
    const ENTRY_POINT: u32 = 15;
    const EXECUTION_MODE: u32 = 16;
    const TYPE_VOID: u32 = 19;
    const TYPE_INT: u32 = 21;
    const TYPE_STRUCT: u32 = 30;
    const TYPE_RUNTIME_ARRAY: u32 = 29;
    const TYPE_FUNCTION: u32 = 33;
    const CONSTANT: u32 = 43;
    const FUNCTION: u32 = 54;
    const FUNCTION_END: u32 = 56;
    const LOAD: u32 = 61;
    const STORE: u32 = 62;
    const DECORATE: u32 = 71;
    const MEMBER_DECORATE: u32 = 72;
    const DECORATE_ID: u32 = 332;
    const IADD: u32 = 128;
    const LABEL: u32 = 248;
    const RETURN: u32 = 253;
    const TYPE_UNTYPED_POINTER: u32 = 4417;
    const UNTYPED_VARIABLE: u32 = 4418;
    const UNTYPED_ACCESS_CHAIN: u32 = 4419;
    const TYPE_BUFFER: u32 = 5115;
    const BUFFER_POINTER: u32 = 5119;
    const ARRAY_STRIDE_ID_EXT: u32 = 5124;
    const CONSTANT_SIZE_OF_EXT: u32 = 5129;

    let mut words = vec![0x0723_0203, 0x0001_0600, 0, 100, 0];
    words.extend(inst(CAPABILITY, &[1]));
    words.extend(inst(CAPABILITY, &[4473]));
    words.extend(inst(CAPABILITY, &[5128]));
    words.extend(inst(EXTENSION, &pack_string("SPV_KHR_untyped_pointers")));
    words.extend(inst(EXTENSION, &pack_string("SPV_EXT_descriptor_heap")));
    words.extend(inst(MEMORY_MODEL, &[0, 1]));
    let mut entry = vec![5, 1];
    entry.extend(pack_string("main"));
    entry.push(10);
    words.extend(inst(ENTRY_POINT, &entry));
    words.extend(inst(EXECUTION_MODE, &[1, 17, 1, 1, 1]));
    words.extend(inst(DECORATE, &[11, 2]));
    words.extend(inst(MEMBER_DECORATE, &[11, 0, 35, 0]));
    words.extend(inst(DECORATE, &[10, 11, 5123]));
    words.extend(inst(DECORATE_ID, &[9, ARRAY_STRIDE_ID_EXT, 22]));
    words.extend(inst(TYPE_VOID, &[2]));
    words.extend(inst(TYPE_INT, &[3, 32, 0]));
    words.extend(inst(CONSTANT, &[3, 4, 0]));
    words.extend(inst(CONSTANT, &[3, 5, 1]));
    words.extend(inst(TYPE_UNTYPED_POINTER, &[6, 0]));
    words.extend(inst(TYPE_UNTYPED_POINTER, &[7, 12]));
    words.extend(inst(TYPE_BUFFER, &[8, 12]));
    words.extend(inst(CONSTANT_SIZE_OF_EXT, &[3, 22, 8]));
    words.extend(inst(TYPE_RUNTIME_ARRAY, &[9, 8]));
    words.extend(inst(UNTYPED_VARIABLE, &[6, 10, 0]));
    words.extend(inst(TYPE_STRUCT, &[11, 3]));
    words.extend(inst(TYPE_FUNCTION, &[12, 2]));
    words.extend(inst(FUNCTION, &[2, 1, 0, 12]));
    words.extend(inst(LABEL, &[13]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[6, 14, 9, 10, 5]));
    words.extend(inst(BUFFER_POINTER, &[7, 15, 14]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[7, 16, 11, 15, 4]));
    words.extend(inst(LOAD, &[3, 17, 16]));
    words.extend(inst(IADD, &[3, 18, 17, 5]));
    words.extend(inst(STORE, &[16, 18]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[6, 19, 9, 10, 4]));
    words.extend(inst(BUFFER_POINTER, &[7, 20, 19]));
    words.extend(inst(UNTYPED_ACCESS_CHAIN, &[7, 21, 11, 20, 4]));
    words.extend(inst(STORE, &[21, 18]));
    words.extend(inst(RETURN, &[]));
    words.extend(inst(FUNCTION_END, &[]));
    words
}

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
    properties: DescriptorHeapPropertiesRaw,
}

fn extension_names(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Result<Vec<std::ffi::CString>, String> {
    let properties = unsafe { instance.enumerate_device_extension_properties(physical) }
        .map_err(|error| format!("device extensions: {error}"))?;
    Ok(properties
        .into_iter()
        .map(|property| {
            unsafe { std::ffi::CStr::from_ptr(property.extension_name.as_ptr()) }.to_owned()
        })
        .collect())
}

fn query_features(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Result<(DescriptorHeapFeaturesRaw, UntypedPointersFeaturesRaw), String> {
    let mut descriptor_heap = DescriptorHeapFeaturesRaw {
        s_type: DESCRIPTOR_HEAP_FEATURES_EXT,
        p_next: std::ptr::null_mut(),
        descriptor_heap: 0,
        descriptor_heap_capture_replay: 0,
    };
    let mut untyped = UntypedPointersFeaturesRaw {
        s_type: UNTYPED_POINTERS_FEATURES_KHR,
        p_next: std::ptr::null_mut(),
        shader_untyped_pointers: 0,
    };
    let mut bda = BufferDeviceAddressFeaturesRaw {
        s_type: vk::StructureType::PHYSICAL_DEVICE_BUFFER_DEVICE_ADDRESS_FEATURES.as_raw(),
        p_next: std::ptr::null_mut(),
        buffer_device_address: 0,
        buffer_device_address_capture_replay: 0,
        buffer_device_address_multi_device: 0,
    };
    untyped.p_next = (&mut bda as *mut BufferDeviceAddressFeaturesRaw).cast();
    descriptor_heap.p_next = (&mut untyped as *mut UntypedPointersFeaturesRaw).cast();
    let mut features = vk::PhysicalDeviceFeatures2 {
        p_next: (&mut descriptor_heap as *mut DescriptorHeapFeaturesRaw).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(physical, &mut features) };
    Ok((descriptor_heap, untyped))
}

fn query_properties(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> DescriptorHeapPropertiesRaw {
    let mut properties = DescriptorHeapPropertiesRaw {
        s_type: DESCRIPTOR_HEAP_PROPERTIES_EXT,
        ..Default::default()
    };
    let mut properties2 = vk::PhysicalDeviceProperties2 {
        p_next: (&mut properties as *mut DescriptorHeapPropertiesRaw).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_properties2(physical, &mut properties2) };
    properties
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
        if !extensions
            .iter()
            .any(|name| name.as_c_str() == DESCRIPTOR_HEAP_EXTENSION)
            || !extensions
                .iter()
                .any(|name| name.as_c_str() == UNTYPED_POINTERS_EXTENSION)
        {
            continue;
        }
        let (descriptor_heap, untyped) = query_features(instance, physical)?;
        if descriptor_heap.descriptor_heap == 0 || untyped.shader_untyped_pointers == 0 {
            continue;
        }
        let properties = query_properties(instance, physical);
        if properties.buffer_descriptor_size == 0 {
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
                    properties,
                });
            }
        }
    }
    Err(
        "descriptor_heap unsupported: no physical device supports VK_EXT_descriptor_heap with untyped pointers and a present queue"
            .to_owned(),
    )
}

fn align_up(value: u64, alignment: u64) -> u64 {
    value.div_ceil(alignment.max(1)) * alignment.max(1)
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

fn allocate_buffer(
    device: &ash::Device,
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    size: u64,
    usage: vk::BufferUsageFlags,
    properties: vk::MemoryPropertyFlags,
) -> Result<(vk::Buffer, vk::DeviceMemory), String> {
    let info = vk::BufferCreateInfo::default()
        .size(size)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = unsafe { device.create_buffer(&info, None) }
        .map_err(|error| format!("create buffer: {error}"))?;
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let memory_type = find_memory_type(instance, physical, &requirements, properties)?;
    let device_address =
        vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
    let mut allocation = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type);
    if usage.contains(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS) {
        allocation.p_next = (&device_address as *const vk::MemoryAllocateFlagsInfo<'_>).cast();
    }
    let memory = unsafe { device.allocate_memory(&allocation, None) }
        .map_err(|error| format!("allocate memory: {error}"))?;
    unsafe { device.bind_buffer_memory(buffer, memory, 0) }
        .map_err(|error| format!("bind buffer memory: {error}"))?;
    Ok((buffer, memory))
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-descriptor-heap-probe")
        .api_version(vk::make_api_version(0, 1, 4, 0));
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
    let create = vk::InstanceCreateInfo::default()
        .application_info(&application)
        .enabled_extension_names(&instance_extensions);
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
    let found = find_physical(&instance, &surface_instance, surface)?;
    let priorities = [1.0f32];
    let queue_create = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities)];
    let mut descriptor_heap = DescriptorHeapFeaturesRaw {
        s_type: DESCRIPTOR_HEAP_FEATURES_EXT,
        p_next: std::ptr::null_mut(),
        descriptor_heap: 1,
        descriptor_heap_capture_replay: 0,
    };
    let mut untyped = UntypedPointersFeaturesRaw {
        s_type: UNTYPED_POINTERS_FEATURES_KHR,
        p_next: std::ptr::null_mut(),
        shader_untyped_pointers: 1,
    };
    let mut bda = BufferDeviceAddressFeaturesRaw {
        s_type: vk::StructureType::PHYSICAL_DEVICE_BUFFER_DEVICE_ADDRESS_FEATURES.as_raw(),
        p_next: std::ptr::null_mut(),
        buffer_device_address: 1,
        buffer_device_address_capture_replay: 0,
        buffer_device_address_multi_device: 0,
    };
    untyped.p_next = (&mut bda as *mut BufferDeviceAddressFeaturesRaw).cast();
    descriptor_heap.p_next = (&mut untyped as *mut UntypedPointersFeaturesRaw).cast();
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        DESCRIPTOR_HEAP_EXTENSION.as_ptr(),
        UNTYPED_POINTERS_EXTENSION.as_ptr(),
    ];
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions);
    device_create.p_next = (&descriptor_heap as *const DescriptorHeapFeaturesRaw).cast();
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

    let attachment = vk::AttachmentDescription::default()
        .format(format.format)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(vk::AttachmentLoadOp::CLEAR)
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

    let heap_alignment = found.properties.resource_heap_alignment.max(1);
    let descriptor_size = found.properties.buffer_descriptor_size;
    let reserved = found.properties.min_resource_heap_reserved_range;
    let used = align_up(descriptor_size * 2, heap_alignment);
    let heap_size = align_up(used + reserved, heap_alignment);
    let heap_usage = vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
        | vk::BufferUsageFlags::from_raw(BUFFER_USAGE_DESCRIPTOR_HEAP_BIT_EXT);
    let host_visible =
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    let (heap_buffer, heap_memory) = allocate_buffer(
        &device,
        &instance,
        found.physical,
        heap_size,
        heap_usage,
        host_visible,
    )?;
    let heap_address = unsafe {
        device
            .get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(heap_buffer))
    };
    if heap_address == 0 {
        return Err("descriptor heap buffer has no device address".to_owned());
    }
    let storage_usage = vk::BufferUsageFlags::STORAGE_BUFFER
        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
        | vk::BufferUsageFlags::TRANSFER_SRC
        | vk::BufferUsageFlags::TRANSFER_DST;
    let device_local = vk::MemoryPropertyFlags::DEVICE_LOCAL;
    let (source_buffer, _source_memory) = allocate_buffer(
        &device,
        &instance,
        found.physical,
        16,
        storage_usage,
        device_local,
    )?;
    let (target_buffer, _target_memory) = allocate_buffer(
        &device,
        &instance,
        found.physical,
        16,
        storage_usage,
        device_local,
    )?;
    let setup_pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(found.queue_family)
                .flags(vk::CommandPoolCreateFlags::TRANSIENT),
            None,
        )
    }
    .map_err(|error| format!("setup command pool: {error}"))?;
    let setup_buffer = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(setup_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("setup command buffer: {error}"))?
    .remove(0);
    unsafe {
        device
            .begin_command_buffer(
                setup_buffer,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .map_err(|error| format!("begin setup buffer: {error}"))?;
        device.cmd_fill_buffer(setup_buffer, source_buffer, 0, 4, 41);
        device.cmd_fill_buffer(setup_buffer, target_buffer, 0, 4, 0);
        device
            .end_command_buffer(setup_buffer)
            .map_err(|error| format!("end setup buffer: {error}"))?;
        device
            .queue_submit(
                queue,
                &[vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&setup_buffer))],
                vk::Fence::null(),
            )
            .map_err(|error| format!("setup submit: {error}"))?;
        device
            .queue_wait_idle(queue)
            .map_err(|error| format!("setup wait: {error}"))?;
        device.destroy_command_pool(setup_pool, None);
    }
    let source_address = unsafe {
        device.get_buffer_device_address(
            &vk::BufferDeviceAddressInfo::default().buffer(source_buffer),
        )
    };
    let target_address = unsafe {
        device.get_buffer_device_address(
            &vk::BufferDeviceAddressInfo::default().buffer(target_buffer),
        )
    };
    let write_descriptors = unsafe {
        let pointer = instance
            .get_device_proc_addr(device.handle(), c"vkWriteResourceDescriptorsEXT".as_ptr())
            .ok_or_else(|| "vkWriteResourceDescriptorsEXT is unavailable".to_owned())?;
        std::mem::transmute::<unsafe extern "system" fn(), WriteResourceDescriptors>(pointer)
    };
    let bind_resource_heap = unsafe {
        let pointer = instance
            .get_device_proc_addr(device.handle(), c"vkCmdBindResourceHeapEXT".as_ptr())
            .ok_or_else(|| "vkCmdBindResourceHeapEXT is unavailable".to_owned())?;
        std::mem::transmute::<unsafe extern "system" fn(), CmdBindHeap>(pointer)
    };
    let mut host_ranges = Vec::new();
    let device_ranges = [
        DeviceAddressRangeRaw {
            address: target_address,
            size: 16,
        },
        DeviceAddressRangeRaw {
            address: source_address,
            size: 16,
        },
    ];
    let heap_pointer = unsafe {
        device
            .map_memory(heap_memory, 0, heap_size, vk::MemoryMapFlags::empty())
            .map_err(|error| format!("map descriptor heap: {error}"))?
    };
    for index in 0..device_ranges.len() {
        host_ranges.push(HostAddressRangeRaw {
            address: unsafe { heap_pointer.add((descriptor_size as usize) * index) }.cast(),
            size: descriptor_size as usize,
        });
    }
    let infos: Vec<ResourceDescriptorInfoRaw> = device_ranges
        .iter()
        .map(|range| ResourceDescriptorInfoRaw {
            s_type: RESOURCE_DESCRIPTOR_INFO_EXT,
            p_next: std::ptr::null(),
            descriptor_type: vk::DescriptorType::STORAGE_BUFFER.as_raw(),
            data: (range as *const DeviceAddressRangeRaw).cast(),
        })
        .collect();
    let result = unsafe {
        write_descriptors(
            device.handle(),
            infos.len() as u32,
            infos.as_ptr(),
            host_ranges.as_ptr(),
        )
    };
    unsafe { device.unmap_memory(heap_memory) };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkWriteResourceDescriptorsEXT: {result:?}"));
    }

    let spirv = untyped_heap_shader();
    let module_create = vk::ShaderModuleCreateInfo::default().code(&spirv);
    let shader = unsafe { device.create_shader_module(&module_create, None) }
        .map_err(|error| format!("shader module: {error}"))?;
    let layout_create = vk::PipelineLayoutCreateInfo::default();
    let pipeline_layout = unsafe { device.create_pipeline_layout(&layout_create, None) }
        .map_err(|error| format!("pipeline layout: {error}"))?;
    let mut flags2 = vk::PipelineCreateFlags2CreateInfoKHR::default().flags(
        vk::PipelineCreateFlags2KHR::from_raw(PIPELINE_CREATE_2_DESCRIPTOR_HEAP_BIT_EXT),
    );
    let stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(shader)
        .name(c"main");
    let pipeline_create = vk::ComputePipelineCreateInfo::default()
        .stage(stage)
        .layout(pipeline_layout)
        .push_next(&mut flags2);
    let pipeline = unsafe {
        device
            .create_compute_pipelines(vk::PipelineCache::null(), &[pipeline_create], None)
            .map_err(|(_, error)| format!("compute pipeline: {error}"))?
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
    let fence_create = vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED);
    let fence = unsafe { device.create_fence(&fence_create, None) }
        .map_err(|error| format!("fence: {error}"))?;
    let semaphore_create = vk::SemaphoreCreateInfo::default();
    let acquire_semaphore = unsafe { device.create_semaphore(&semaphore_create, None) }
        .map_err(|error| format!("acquire semaphore: {error}"))?;
    let render_semaphore = unsafe { device.create_semaphore(&semaphore_create, None) }
        .map_err(|error| format!("render semaphore: {error}"))?;
    let reserved_offset = if reserved == 0 {
        0
    } else {
        heap_size - reserved
    };
    let bind_info = BindHeapInfoRaw {
        s_type: BIND_HEAP_INFO_EXT,
        p_next: std::ptr::null(),
        heap_range: DeviceAddressRangeRaw {
            address: heap_address,
            size: heap_size,
        },
        reserved_range_offset: reserved_offset,
        reserved_range_size: reserved,
    };
    for (index, command_buffer) in buffers.iter().enumerate() {
        let begin = vk::CommandBufferBeginInfo::default();
        unsafe {
            device
                .begin_command_buffer(*command_buffer, &begin)
                .map_err(|error| format!("begin command buffer: {error}"))?;
            device.cmd_bind_pipeline(*command_buffer, vk::PipelineBindPoint::COMPUTE, pipeline);
            bind_resource_heap(*command_buffer, &bind_info);
            device.cmd_dispatch(*command_buffer, 1, 1, 1);
        }
        let area = vk::Rect2D {
            offset: vk::Offset2D { x: 0, y: 0 },
            extent: vk::Extent2D {
                width: 64,
                height: 64,
            },
        };
        let clear = vk::ClearValue {
            color: vk::ClearColorValue {
                float32: [64.0 / 255.0, 128.0 / 255.0, 192.0 / 255.0, 1.0],
            },
        };
        let pass_begin = vk::RenderPassBeginInfo::default()
            .render_pass(render_pass)
            .framebuffer(framebuffers[index])
            .render_area(area)
            .clear_values(std::slice::from_ref(&clear));
        unsafe {
            device.cmd_begin_render_pass(*command_buffer, &pass_begin, vk::SubpassContents::INLINE);
            device.cmd_end_render_pass(*command_buffer);
            device
                .end_command_buffer(*command_buffer)
                .map_err(|error| format!("end command buffer: {error}"))?;
        }
    }
    let _ = (heap_buffer, source_buffer, target_buffer);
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
        match unsafe { swapchain_device.queue_present(queue, &present) } {
            Ok(_) | Err(vk::Result::SUBOPTIMAL_KHR) => {}
            Err(error) => return Err(format!("present: {error}")),
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        device.device_wait_idle().ok();
    }
    let staging = allocate_buffer(
        &device,
        &instance,
        found.physical,
        32,
        vk::BufferUsageFlags::TRANSFER_DST,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let readback_pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(found.queue_family)
                .flags(vk::CommandPoolCreateFlags::TRANSIENT),
            None,
        )
    }
    .map_err(|error| format!("readback command pool: {error}"))?;
    let readback = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(readback_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("readback command buffer: {error}"))?
    .remove(0);
    unsafe {
        device
            .begin_command_buffer(
                readback,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .map_err(|error| format!("begin readback: {error}"))?;
        device.cmd_copy_buffer(
            readback,
            source_buffer,
            staging.0,
            &[vk::BufferCopy::default().size(16)],
        );
        device.cmd_copy_buffer(
            readback,
            target_buffer,
            staging.0,
            &[vk::BufferCopy {
                src_offset: 0,
                dst_offset: 16,
                size: 16,
            }],
        );
        device
            .end_command_buffer(readback)
            .map_err(|error| format!("end readback: {error}"))?;
        device
            .queue_submit(
                queue,
                &[vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&readback))],
                vk::Fence::null(),
            )
            .map_err(|error| format!("readback submit: {error}"))?;
        device
            .queue_wait_idle(queue)
            .map_err(|error| format!("readback wait: {error}"))?;
        let pointer = device
            .map_memory(staging.1, 0, 32, vk::MemoryMapFlags::empty())
            .map_err(|error| format!("readback map: {error}"))?;
        let words = std::slice::from_raw_parts(pointer.cast::<u32>(), 8);
        let values = [words[0], words[4]];
        device.unmap_memory(staging.1);
        device.destroy_command_pool(readback_pool, None);
        if values != [42, 42] {
            return Err(format!("descriptor heap output: {values:?}"));
        }
    }
    Ok(())
}

fn main() {
    if let Err(message) = run() {
        eprintln!("probe error: {message}");
        std::process::exit(1);
    }
}
