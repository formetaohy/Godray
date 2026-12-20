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

const ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY: vk::BufferUsageFlags =
    vk::BufferUsageFlags::from_raw(1 << 19);
const ACCELERATION_STRUCTURE_STORAGE: vk::BufferUsageFlags =
    vk::BufferUsageFlags::from_raw(1 << 20);
const COMPRESSED_DATA_DGF1: u64 = 0x2_0000_0000;
const PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD: vk::PipelineStageFlags2 =
    vk::PipelineStageFlags2::from_raw(1 << 25);
const ACCESS_ACCELERATION_STRUCTURE_READ: vk::AccessFlags2 = vk::AccessFlags2::from_raw(1 << 21);
const ACCESS_ACCELERATION_STRUCTURE_WRITE: vk::AccessFlags2 = vk::AccessFlags2::from_raw(1 << 22);
const STRUCTURE_TYPE_PHYSICAL_DEVICE_DENSE_GEOMETRY_FORMAT_FEATURES_AMDX: i32 = 1_000_478_000;
const STRUCTURE_TYPE_ACCELERATION_STRUCTURE_DENSE_GEOMETRY_FORMAT_TRIANGLES_DATA_AMDX: i32 =
    1_000_478_001;
const GEOMETRY_TYPE_DENSE_GEOMETRY_FORMAT_TRIANGLES_AMDX: i32 = 1_000_478_000;
const EXTENSION_AMDX_DENSE_GEOMETRY_FORMAT: &std::ffi::CStr = c"VK_AMDX_dense_geometry_format";

const DGF_BLOCKS_HEX: &str = concat!(
    "0610c20e7ffeffff33ffffff030000006400000000a000a05005820100000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "000000000000000000000000000000000000000000000000000000000000007c",
    "060840068000000073000000a30000000a00002044332211810c10f000100000",
    "000000000000000000000000000001d007000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000"
);

#[repr(C)]
struct DenseGeometryFormatFeaturesAmdx {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    dense_geometry_format: u32,
}

#[repr(C)]
struct DenseGeometryFormatTrianglesDataAmdx {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    compressed_data: vk::DeviceAddress,
    data_size: vk::DeviceSize,
    num_triangles: u32,
    num_vertices: u32,
    max_primitive_index: u32,
    max_geometry_index: u32,
    format: i32,
}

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
            let class_name = wide("lampas-vk-dense-geometry-probe");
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
            let title = wide("lampas vk dense geometry probe");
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

fn align_up(value: u64, alignment: u64) -> u64 {
    value.div_ceil(alignment.max(1)) * alignment.max(1)
}

fn dense_geometry_blocks() -> Vec<u8> {
    DGF_BLOCKS_HEX
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
    acceleration_properties: vk::PhysicalDeviceAccelerationStructurePropertiesKHR<'static>,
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
        if !has_extension(instance, physical, ash::khr::swapchain::NAME)?
            || !has_extension(instance, physical, ash::khr::acceleration_structure::NAME)?
            || !has_extension(instance, physical, EXTENSION_AMDX_DENSE_GEOMETRY_FORMAT)?
        {
            continue;
        }
        let mut properties = vk::PhysicalDeviceProperties2::default();
        unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
        if properties.properties.api_version < vk::make_api_version(0, 1, 4, 0) {
            continue;
        }
        let vulkan13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
        let vulkan12 = vk::PhysicalDeviceVulkan12Features {
            p_next: std::ptr::from_ref(&vulkan13).cast_mut().cast(),
            ..vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true)
        };
        let acceleration = vk::PhysicalDeviceAccelerationStructureFeaturesKHR {
            p_next: std::ptr::from_ref(&vulkan12).cast_mut().cast(),
            ..vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default()
                .acceleration_structure(true)
        };
        let dense = DenseGeometryFormatFeaturesAmdx {
            s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_DENSE_GEOMETRY_FORMAT_FEATURES_AMDX,
            p_next: std::ptr::from_ref(&acceleration).cast(),
            dense_geometry_format: 0,
        };
        let mut features = vk::PhysicalDeviceFeatures2 {
            p_next: std::ptr::from_ref(&dense).cast_mut().cast(),
            ..Default::default()
        };
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        if acceleration.acceleration_structure != vk::TRUE
            || dense.dense_geometry_format != vk::TRUE
            || vulkan12.buffer_device_address != vk::TRUE
            || vulkan13.synchronization2 != vk::TRUE
        {
            continue;
        }
        let mut acceleration_properties =
            vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default();
        let mut properties2 =
            vk::PhysicalDeviceProperties2::default().push_next(&mut acceleration_properties);
        unsafe { instance.get_physical_device_properties2(physical, &mut properties2) };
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
                    acceleration_properties,
                });
            }
        }
    }
    Err(
        "dense geometry format unsupported: no physical device supports VK_AMDX_dense_geometry_format with its feature enabled, VK_KHR_acceleration_structure, buffer device addresses, Vulkan 1.4 and present"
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

fn create_address_buffer(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    size: u64,
    usage: vk::BufferUsageFlags,
    usage2: Option<u64>,
    flags: vk::MemoryPropertyFlags,
) -> Result<(vk::Buffer, vk::DeviceMemory, vk::DeviceAddress), String> {
    let combined_usage = usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
    let mut wide_usage = usage2.map(|usage2| {
        vk::BufferUsageFlags2CreateInfoKHR::default().usage(vk::BufferUsageFlags2KHR::from_raw(
            usage2 | u64::from(combined_usage.as_raw()),
        ))
    });
    let mut info = vk::BufferCreateInfo::default()
        .size(size.max(1))
        .usage(if wide_usage.is_some() {
            vk::BufferUsageFlags::empty()
        } else {
            combined_usage
        })
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    if let Some(wide_usage) = wide_usage.as_mut() {
        info.p_next = (wide_usage as *const vk::BufferUsageFlags2CreateInfoKHR<'_>).cast();
    }
    let buffer = unsafe { device.create_buffer(&info, None) }
        .map_err(|error| format!("create buffer: {error}"))?;
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let memory_type = find_memory_type(instance, physical, &requirements, flags)?;
    let mut address_info =
        vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
    let allocation = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size.max(1))
        .memory_type_index(memory_type)
        .push_next(&mut address_info);
    let memory = unsafe { device.allocate_memory(&allocation, None) }
        .map_err(|error| format!("allocate buffer memory: {error}"))?;
    unsafe { device.bind_buffer_memory(buffer, memory, 0) }
        .map_err(|error| format!("bind buffer memory: {error}"))?;
    let address_info = vk::BufferDeviceAddressInfo::default().buffer(buffer);
    let address = unsafe { device.get_buffer_device_address(&address_info) };
    Ok((buffer, memory, address))
}

fn write_mapped(
    device: &ash::Device,
    memory: vk::DeviceMemory,
    offset: u64,
    bytes: &[u8],
) -> Result<(), String> {
    let length = offset + bytes.len() as u64;
    let pointer = unsafe { device.map_memory(memory, 0, length, vk::MemoryMapFlags::empty()) }
        .map_err(|error| format!("map memory: {error}"))?;
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            pointer.cast::<u8>().add(offset as usize),
            bytes.len(),
        );
        device.unmap_memory(memory);
    }
    Ok(())
}

struct Resources {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    address: vk::DeviceAddress,
    blas: vk::AccelerationStructureKHR,
    blas_buffer: vk::Buffer,
    blas_memory: vk::DeviceMemory,
    scratch_buffer: vk::Buffer,
    scratch_memory: vk::DeviceMemory,
    scratch_address: vk::DeviceAddress,
}

fn create_resources(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    found: &Found,
) -> Result<Resources, String> {
    let scratch_alignment = u64::from(
        found
            .acceleration_properties
            .min_acceleration_structure_scratch_offset_alignment
            .max(1),
    );
    let blocks = dense_geometry_blocks();
    let (buffer, memory, base) = create_address_buffer(
        instance,
        physical,
        device,
        blocks.len() as u64 + 128,
        ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
        Some(COMPRESSED_DATA_DGF1),
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let offset = align_up(base, 128) - base;
    let address = base + offset;
    write_mapped(device, memory, offset, &blocks)?;
    let data = DenseGeometryFormatTrianglesDataAmdx {
        s_type: STRUCTURE_TYPE_ACCELERATION_STRUCTURE_DENSE_GEOMETRY_FORMAT_TRIANGLES_DATA_AMDX,
        p_next: std::ptr::null(),
        compressed_data: address,
        data_size: blocks.len() as u64,
        num_triangles: 4,
        num_vertices: 8,
        max_primitive_index: 102,
        max_geometry_index: 1000,
        format: 0,
    };
    let mut geometry = vk::AccelerationStructureGeometryKHR::default()
        .flags(vk::GeometryFlagsKHR::empty())
        .geometry_type(vk::GeometryTypeKHR::from_raw(
            GEOMETRY_TYPE_DENSE_GEOMETRY_FORMAT_TRIANGLES_AMDX,
        ));
    geometry.p_next = std::ptr::from_ref(&data).cast();
    let geometries = [geometry];
    let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .geometries(&geometries);
    let counts = [4u32];
    let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
    unsafe {
        acceleration.get_acceleration_structure_build_sizes(
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &info,
            &counts,
            &mut sizes,
        )
    };
    let size = sizes.acceleration_structure_size.max(1);
    let (blas_buffer, blas_memory, _) = create_address_buffer(
        instance,
        physical,
        device,
        size,
        ACCELERATION_STRUCTURE_STORAGE,
        None,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let create = vk::AccelerationStructureCreateInfoKHR::default()
        .buffer(blas_buffer)
        .offset(0)
        .size(size)
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL);
    let blas = unsafe { acceleration.create_acceleration_structure(&create, None) }
        .map_err(|error| format!("create bottom-level acceleration structure: {error}"))?;
    let (scratch_buffer, scratch_memory, scratch_base) = create_address_buffer(
        instance,
        physical,
        device,
        sizes.build_scratch_size.max(1) + scratch_alignment,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        None,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let scratch_address = align_up(scratch_base, scratch_alignment);
    Ok(Resources {
        buffer,
        memory,
        address,
        blas,
        blas_buffer,
        blas_memory,
        scratch_buffer,
        scratch_memory,
        scratch_address,
    })
}

fn record_acceleration_barrier(
    device: &ash::Device,
    command: vk::CommandBuffer,
    src_stage: vk::PipelineStageFlags2,
    src_access: vk::AccessFlags2,
    dst_stage: vk::PipelineStageFlags2,
    dst_access: vk::AccessFlags2,
) {
    let barrier = vk::MemoryBarrier2::default()
        .src_stage_mask(src_stage)
        .src_access_mask(src_access)
        .dst_stage_mask(dst_stage)
        .dst_access_mask(dst_access);
    let dependency = vk::DependencyInfo::default().memory_barriers(std::slice::from_ref(&barrier));
    unsafe {
        device.cmd_pipeline_barrier2(command, &dependency);
    }
}

fn record_acceleration_build(
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    command: vk::CommandBuffer,
    resources: &Resources,
) {
    let data = DenseGeometryFormatTrianglesDataAmdx {
        s_type: STRUCTURE_TYPE_ACCELERATION_STRUCTURE_DENSE_GEOMETRY_FORMAT_TRIANGLES_DATA_AMDX,
        p_next: std::ptr::null(),
        compressed_data: resources.address,
        data_size: 256,
        num_triangles: 4,
        num_vertices: 8,
        max_primitive_index: 102,
        max_geometry_index: 1000,
        format: 0,
    };
    let mut geometry = vk::AccelerationStructureGeometryKHR::default()
        .flags(vk::GeometryFlagsKHR::empty())
        .geometry_type(vk::GeometryTypeKHR::from_raw(
            GEOMETRY_TYPE_DENSE_GEOMETRY_FORMAT_TRIANGLES_AMDX,
        ));
    geometry.p_next = std::ptr::from_ref(&data).cast();
    let geometries = [geometry];
    let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .dst_acceleration_structure(resources.blas)
        .geometries(&geometries)
        .scratch_data(vk::DeviceOrHostAddressKHR {
            device_address: resources.scratch_address,
        });
    record_acceleration_barrier(
        device,
        command,
        vk::PipelineStageFlags2::HOST,
        vk::AccessFlags2::HOST_WRITE,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD,
        ACCESS_ACCELERATION_STRUCTURE_READ,
    );
    let ranges: [*const vk::AccelerationStructureBuildRangeInfoKHR; 1] = [std::ptr::null()];
    unsafe {
        (acceleration.fp().cmd_build_acceleration_structures_khr)(
            command,
            1,
            std::ptr::from_ref(&info),
            ranges.as_ptr(),
        );
    }
    record_acceleration_barrier(
        device,
        command,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD,
        ACCESS_ACCELERATION_STRUCTURE_WRITE,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD,
        ACCESS_ACCELERATION_STRUCTURE_READ,
    );
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-dense-geometry-probe")
        .application_version(1)
        .api_version(vk::make_api_version(0, 1, 4, 0));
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
    let vulkan13_feature = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    let vulkan12_feature = vk::PhysicalDeviceVulkan12Features {
        p_next: std::ptr::from_ref(&vulkan13_feature).cast_mut().cast(),
        ..vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true)
    };
    let acceleration_feature = vk::PhysicalDeviceAccelerationStructureFeaturesKHR {
        p_next: std::ptr::from_ref(&vulkan12_feature).cast_mut().cast(),
        ..vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default().acceleration_structure(true)
    };
    let dense_feature = DenseGeometryFormatFeaturesAmdx {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_DENSE_GEOMETRY_FORMAT_FEATURES_AMDX,
        p_next: std::ptr::from_ref(&acceleration_feature).cast(),
        dense_geometry_format: 1,
    };
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        ash::khr::acceleration_structure::NAME.as_ptr(),
        ash::khr::deferred_host_operations::NAME.as_ptr(),
        EXTENSION_AMDX_DENSE_GEOMETRY_FORMAT.as_ptr(),
    ];
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions);
    device_create.p_next = std::ptr::from_ref(&dense_feature).cast();
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let acceleration_device = ash::khr::acceleration_structure::Device::new(&instance, &device);
    let resources = create_resources(
        &instance,
        found.physical,
        &device,
        &acceleration_device,
        &found,
    )?;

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
    let mut first_frame = true;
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
            record_acceleration_build(&device, &acceleration_device, command, &resources);
            let clear = vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.25, 0.5, 0.75, 1.0],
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
            if first_frame {
                first_frame = false;
                println!("probe ready");
            }
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        device.device_wait_idle().ok();
        acceleration_device.destroy_acceleration_structure(resources.blas, None);
        device.destroy_buffer(resources.buffer, None);
        device.free_memory(resources.memory, None);
        device.destroy_buffer(resources.blas_buffer, None);
        device.free_memory(resources.blas_memory, None);
        device.destroy_buffer(resources.scratch_buffer, None);
        device.free_memory(resources.scratch_memory, None);
        device.destroy_semaphore(acquire, None);
        device.destroy_semaphore(rendered, None);
        device.destroy_command_pool(pool, None);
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
