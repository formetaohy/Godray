#![cfg(target_os = "windows")]

use std::mem::size_of;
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

const MICROMAP_BUILD_INPUT_READ_ONLY: vk::BufferUsageFlags =
    vk::BufferUsageFlags::from_raw(1 << 23);
const MICROMAP_STORAGE: vk::BufferUsageFlags = vk::BufferUsageFlags::from_raw(1 << 24);
const PIPELINE_STAGE_MICROMAP_BUILD: vk::PipelineStageFlags2 =
    vk::PipelineStageFlags2::from_raw(1 << 30);
const ACCESS_MICROMAP_READ: vk::AccessFlags2 = vk::AccessFlags2::from_raw(1 << 44);
const ACCESS_MICROMAP_WRITE: vk::AccessFlags2 = vk::AccessFlags2::from_raw(1 << 45);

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
            let class_name = wide("lampas-vk-opacity-micromap-probe");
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
            let title = wide("lampas vk opacity micromap probe");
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
            || !has_extension(instance, physical, ash::khr::deferred_host_operations::NAME)?
            || !has_extension(instance, physical, ash::ext::opacity_micromap::NAME)?
        {
            continue;
        }
        let mut properties = vk::PhysicalDeviceProperties2::default();
        unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
        if properties.properties.api_version < vk::API_VERSION_1_3 {
            continue;
        }
        let mut acceleration = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
        let mut opacity = vk::PhysicalDeviceOpacityMicromapFeaturesEXT::default();
        let mut vulkan12 = vk::PhysicalDeviceVulkan12Features::default();
        let mut vulkan13 = vk::PhysicalDeviceVulkan13Features::default();
        let mut features = vk::PhysicalDeviceFeatures2::default()
            .push_next(&mut acceleration)
            .push_next(&mut opacity)
            .push_next(&mut vulkan12)
            .push_next(&mut vulkan13);
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        let supported = acceleration.acceleration_structure == vk::TRUE
            && opacity.micromap == vk::TRUE
            && vulkan12.buffer_device_address == vk::TRUE
            && vulkan13.synchronization2 == vk::TRUE;
        if !supported {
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
        "opacity micromap unsupported: no physical device supports VK_EXT_opacity_micromap with VK_KHR_acceleration_structure, buffer device addresses and present"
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
    flags: vk::MemoryPropertyFlags,
) -> Result<(vk::Buffer, vk::DeviceMemory, vk::DeviceAddress), String> {
    let info = vk::BufferCreateInfo::default()
        .size(size.max(1))
        .usage(usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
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

fn create_upload_buffer(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    bytes: &[u8],
    usage: vk::BufferUsageFlags,
    alignment: u64,
) -> Result<(vk::Buffer, vk::DeviceMemory, vk::DeviceAddress), String> {
    let (buffer, memory, base) = create_address_buffer(
        instance,
        physical,
        device,
        bytes.len() as u64 + alignment.max(1),
        usage,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let offset = align_up(base, alignment) - base;
    write_mapped(device, memory, offset, bytes)?;
    Ok((buffer, memory, base + offset))
}

struct Resources {
    micromap: vk::MicromapEXT,
    micromap_buffer: vk::Buffer,
    micromap_memory: vk::DeviceMemory,
    micromap_data_buffer: vk::Buffer,
    micromap_data_memory: vk::DeviceMemory,
    micromap_data_address: vk::DeviceAddress,
    micromap_triangle_buffer: vk::Buffer,
    micromap_triangle_memory: vk::DeviceMemory,
    micromap_triangle_address: vk::DeviceAddress,
    micromap_scratch_buffer: vk::Buffer,
    micromap_scratch_memory: vk::DeviceMemory,
    micromap_scratch_address: vk::DeviceAddress,
    blas: vk::AccelerationStructureKHR,
    blas_buffer: vk::Buffer,
    blas_memory: vk::DeviceMemory,
    blas_scratch_buffer: vk::Buffer,
    blas_scratch_memory: vk::DeviceMemory,
    blas_scratch_address: vk::DeviceAddress,
    vertex_buffer: vk::Buffer,
    vertex_memory: vk::DeviceMemory,
    vertex_address: vk::DeviceAddress,
    omm_index_buffer: vk::Buffer,
    omm_index_memory: vk::DeviceMemory,
    omm_index_address: vk::DeviceAddress,
}

fn usage_counts() -> [vk::MicromapUsageEXT; 1] {
    [vk::MicromapUsageEXT::default()
        .count(1)
        .subdivision_level(0)
        .format(1)]
}

fn create_resources(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    opacity: &ash::ext::opacity_micromap::Device,
    found: &Found,
) -> Result<Resources, String> {
    let triangle = vk::MicromapTriangleEXT {
        data_offset: 0,
        subdivision_level: 0,
        format: 1,
    };
    let triangle_bytes = unsafe {
        std::slice::from_raw_parts(
            std::ptr::from_ref(&triangle).cast::<u8>(),
            size_of::<vk::MicromapTriangleEXT>(),
        )
    };
    let (micromap_data_buffer, micromap_data_memory, micromap_data_address) = create_upload_buffer(
        instance,
        physical,
        device,
        &[0xffu8],
        MICROMAP_BUILD_INPUT_READ_ONLY,
        256,
    )?;
    let (micromap_triangle_buffer, micromap_triangle_memory, micromap_triangle_address) =
        create_upload_buffer(
            instance,
            physical,
            device,
            triangle_bytes,
            MICROMAP_BUILD_INPUT_READ_ONLY,
            256,
        )?;
    let micromap_usage = usage_counts();
    let micromap_info = vk::MicromapBuildInfoEXT::default()
        .ty(vk::MicromapTypeEXT::OPACITY_MICROMAP)
        .flags(vk::BuildMicromapFlagsEXT::PREFER_FAST_TRACE)
        .mode(vk::BuildMicromapModeEXT::BUILD)
        .usage_counts(&micromap_usage)
        .data(vk::DeviceOrHostAddressConstKHR {
            device_address: micromap_data_address,
        })
        .triangle_array(vk::DeviceOrHostAddressConstKHR {
            device_address: micromap_triangle_address,
        })
        .triangle_array_stride(size_of::<vk::MicromapTriangleEXT>() as u64);
    let mut sizes = vk::MicromapBuildSizesInfoEXT::default();
    unsafe {
        (opacity.fp().get_micromap_build_sizes_ext)(
            device.handle(),
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &micromap_info,
            &mut sizes,
        );
    }
    let micromap_size = sizes.micromap_size.max(1);
    let use_buffer = |size: u64, usage: vk::BufferUsageFlags, flags: vk::MemoryPropertyFlags| {
        create_address_buffer(instance, physical, device, size, usage, flags)
    };
    let (micromap_buffer, micromap_memory, _) = use_buffer(
        micromap_size,
        MICROMAP_STORAGE,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let mut micromap = vk::MicromapEXT::null();
    let create_info = vk::MicromapCreateInfoEXT::default()
        .buffer(micromap_buffer)
        .offset(0)
        .size(micromap_size)
        .ty(vk::MicromapTypeEXT::OPACITY_MICROMAP);
    let result = unsafe {
        (opacity.fp().create_micromap_ext)(
            device.handle(),
            &create_info,
            std::ptr::null(),
            &mut micromap,
        )
    };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkCreateMicromapEXT: {result}"));
    }
    let scratch_alignment = u64::from(
        found
            .acceleration_properties
            .min_acceleration_structure_scratch_offset_alignment
            .max(1),
    );
    let (micromap_scratch_buffer, micromap_scratch_memory, micromap_scratch_base) = use_buffer(
        sizes.build_scratch_size.max(1) + scratch_alignment,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let micromap_scratch_address = align_up(micromap_scratch_base, scratch_alignment);

    let vertices: [[f32; 3]; 3] = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]];
    let vertex_bytes: Vec<u8> = vertices
        .iter()
        .flat_map(|vertex| vertex.iter().flat_map(|value| value.to_le_bytes()))
        .collect();
    let (vertex_buffer, vertex_memory, vertex_address) = create_upload_buffer(
        instance,
        physical,
        device,
        &vertex_bytes,
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
        16,
    )?;
    let omm_index = 0u32.to_le_bytes();
    let (omm_index_buffer, omm_index_memory, omm_index_address) = create_upload_buffer(
        instance,
        physical,
        device,
        &omm_index,
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
            | MICROMAP_BUILD_INPUT_READ_ONLY,
        4,
    )?;

    let omm_usage = usage_counts();
    let omm_linkage = vk::AccelerationStructureTrianglesOpacityMicromapEXT::default()
        .index_type(vk::IndexType::UINT32)
        .index_buffer(vk::DeviceOrHostAddressConstKHR {
            device_address: omm_index_address,
        })
        .index_stride(4)
        .base_triangle(0)
        .usage_counts(&omm_usage)
        .micromap(micromap);
    let mut triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
        .vertex_format(vk::Format::R32G32B32_SFLOAT)
        .vertex_data(vk::DeviceOrHostAddressConstKHR {
            device_address: vertex_address,
        })
        .vertex_stride(12)
        .max_vertex(2)
        .index_type(vk::IndexType::NONE_KHR);
    triangles.p_next = std::ptr::from_ref(&omm_linkage).cast();
    let geometry = [vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
        .geometry(vk::AccelerationStructureGeometryDataKHR { triangles })];
    let blas_info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .geometries(&geometry);
    let mut blas_sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
    unsafe {
        acceleration.get_acceleration_structure_build_sizes(
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &blas_info,
            &[1],
            &mut blas_sizes,
        )
    };
    let blas_size = blas_sizes.acceleration_structure_size.max(1);
    let (blas_buffer, blas_memory, _) = use_buffer(
        blas_size,
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let blas_create = vk::AccelerationStructureCreateInfoKHR::default()
        .buffer(blas_buffer)
        .offset(0)
        .size(blas_size)
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL);
    let blas = unsafe { acceleration.create_acceleration_structure(&blas_create, None) }
        .map_err(|error| format!("create BLAS: {error}"))?;
    let (blas_scratch_buffer, blas_scratch_memory, blas_scratch_base) = use_buffer(
        blas_sizes.build_scratch_size.max(1) + scratch_alignment,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let blas_scratch_address = align_up(blas_scratch_base, scratch_alignment);
    Ok(Resources {
        micromap,
        micromap_buffer,
        micromap_memory,
        micromap_data_buffer,
        micromap_data_memory,
        micromap_data_address,
        micromap_triangle_buffer,
        micromap_triangle_memory,
        micromap_triangle_address,
        micromap_scratch_buffer,
        micromap_scratch_memory,
        micromap_scratch_address,
        blas,
        blas_buffer,
        blas_memory,
        blas_scratch_buffer,
        blas_scratch_memory,
        blas_scratch_address,
        vertex_buffer,
        vertex_memory,
        vertex_address,
        omm_index_buffer,
        omm_index_memory,
        omm_index_address,
    })
}

fn record_builds(
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    opacity: &ash::ext::opacity_micromap::Device,
    command: vk::CommandBuffer,
    resources: &Resources,
) {
    let micromap_usage = usage_counts();
    let micromap_info = vk::MicromapBuildInfoEXT::default()
        .ty(vk::MicromapTypeEXT::OPACITY_MICROMAP)
        .flags(vk::BuildMicromapFlagsEXT::PREFER_FAST_TRACE)
        .mode(vk::BuildMicromapModeEXT::BUILD)
        .dst_micromap(resources.micromap)
        .usage_counts(&micromap_usage)
        .data(vk::DeviceOrHostAddressConstKHR {
            device_address: resources.micromap_data_address,
        })
        .scratch_data(vk::DeviceOrHostAddressKHR {
            device_address: resources.micromap_scratch_address,
        })
        .triangle_array(vk::DeviceOrHostAddressConstKHR {
            device_address: resources.micromap_triangle_address,
        })
        .triangle_array_stride(size_of::<vk::MicromapTriangleEXT>() as u64);
    unsafe {
        (opacity.fp().cmd_build_micromaps_ext)(command, 1, &micromap_info);
    }
    let memory_barrier = vk::MemoryBarrier2::default()
        .src_stage_mask(PIPELINE_STAGE_MICROMAP_BUILD)
        .src_access_mask(ACCESS_MICROMAP_WRITE)
        .dst_stage_mask(vk::PipelineStageFlags2::ACCELERATION_STRUCTURE_BUILD_KHR)
        .dst_access_mask(ACCESS_MICROMAP_READ);
    let dependency =
        vk::DependencyInfo::default().memory_barriers(std::slice::from_ref(&memory_barrier));
    unsafe {
        device.cmd_pipeline_barrier2(command, &dependency);
    }

    let omm_usage = usage_counts();
    let omm_linkage = vk::AccelerationStructureTrianglesOpacityMicromapEXT::default()
        .index_type(vk::IndexType::UINT32)
        .index_buffer(vk::DeviceOrHostAddressConstKHR {
            device_address: resources.omm_index_address,
        })
        .index_stride(4)
        .base_triangle(0)
        .usage_counts(&omm_usage)
        .micromap(resources.micromap);
    let mut triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
        .vertex_format(vk::Format::R32G32B32_SFLOAT)
        .vertex_data(vk::DeviceOrHostAddressConstKHR {
            device_address: resources.vertex_address,
        })
        .vertex_stride(12)
        .max_vertex(2)
        .index_type(vk::IndexType::NONE_KHR);
    triangles.p_next = std::ptr::from_ref(&omm_linkage).cast();
    let geometry = [vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
        .geometry(vk::AccelerationStructureGeometryDataKHR { triangles })];
    let blas_info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .dst_acceleration_structure(resources.blas)
        .geometries(&geometry)
        .scratch_data(vk::DeviceOrHostAddressKHR {
            device_address: resources.blas_scratch_address,
        });
    let range = vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(1);
    unsafe {
        acceleration.cmd_build_acceleration_structures(command, &[blas_info], &[&[range]]);
    }
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-opacity-micromap-probe")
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
    let mut acceleration_feature =
        vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default().acceleration_structure(true);
    let mut opacity_feature =
        vk::PhysicalDeviceOpacityMicromapFeaturesEXT::default().micromap(true);
    let mut vulkan12_feature =
        vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true);
    let mut vulkan13_feature = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        ash::khr::acceleration_structure::NAME.as_ptr(),
        ash::khr::deferred_host_operations::NAME.as_ptr(),
        ash::ext::opacity_micromap::NAME.as_ptr(),
    ];
    let device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions)
        .push_next(&mut acceleration_feature)
        .push_next(&mut opacity_feature)
        .push_next(&mut vulkan12_feature)
        .push_next(&mut vulkan13_feature);
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let acceleration_device = ash::khr::acceleration_structure::Device::new(&instance, &device);
    let opacity_device = ash::ext::opacity_micromap::Device::new(&instance, &device);
    let resources = create_resources(
        &instance,
        found.physical,
        &device,
        &acceleration_device,
        &opacity_device,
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
            record_builds(
                &device,
                &acceleration_device,
                &opacity_device,
                command,
                &resources,
            );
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
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        device.device_wait_idle().ok();
        acceleration_device.destroy_acceleration_structure(resources.blas, None);
        (opacity_device.fp().destroy_micromap_ext)(
            device.handle(),
            resources.micromap,
            std::ptr::null(),
        );
        device.destroy_buffer(resources.micromap_buffer, None);
        device.free_memory(resources.micromap_memory, None);
        device.destroy_buffer(resources.micromap_data_buffer, None);
        device.free_memory(resources.micromap_data_memory, None);
        device.destroy_buffer(resources.micromap_triangle_buffer, None);
        device.free_memory(resources.micromap_triangle_memory, None);
        device.destroy_buffer(resources.micromap_scratch_buffer, None);
        device.free_memory(resources.micromap_scratch_memory, None);
        device.destroy_buffer(resources.blas_buffer, None);
        device.free_memory(resources.blas_memory, None);
        device.destroy_buffer(resources.blas_scratch_buffer, None);
        device.free_memory(resources.blas_scratch_memory, None);
        device.destroy_buffer(resources.vertex_buffer, None);
        device.free_memory(resources.vertex_memory, None);
        device.destroy_buffer(resources.omm_index_buffer, None);
        device.free_memory(resources.omm_index_memory, None);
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
