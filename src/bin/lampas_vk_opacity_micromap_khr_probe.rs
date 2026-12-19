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

const ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY: vk::BufferUsageFlags =
    vk::BufferUsageFlags::from_raw(1 << 19);
const ACCELERATION_STRUCTURE_STORAGE: vk::BufferUsageFlags =
    vk::BufferUsageFlags::from_raw(1 << 20);
const PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD: vk::PipelineStageFlags2 =
    vk::PipelineStageFlags2::from_raw(1 << 25);
const PIPELINE_STAGE_ACCELERATION_STRUCTURE_COPY: vk::PipelineStageFlags2 =
    vk::PipelineStageFlags2::from_raw(1 << 28);
const ACCESS_ACCELERATION_STRUCTURE_READ: vk::AccessFlags2 = vk::AccessFlags2::from_raw(1 << 21);
const ACCESS_ACCELERATION_STRUCTURE_WRITE: vk::AccessFlags2 = vk::AccessFlags2::from_raw(1 << 22);
const STRUCTURE_TYPE_PHYSICAL_DEVICE_OPACITY_MICROMAP_FEATURES_KHR: i32 = 1_000_623_000;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_DEVICE_ADDRESS_COMMANDS_FEATURES_KHR: i32 = 1_000_318_006;
const STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_MICROMAP_DATA_KHR: i32 = 1_000_623_002;
const STRUCTURE_TYPE_ACCELERATION_STRUCTURE_TRIANGLES_OPACITY_MICROMAP_KHR: i32 = 1_000_623_003;
const STRUCTURE_TYPE_ACCELERATION_STRUCTURE_CREATE_INFO_2_KHR: i32 = 1_000_318_015;
const ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR: i32 = 1_000_623_000;
const GEOMETRY_TYPE_MICROMAP_KHR: i32 = 1_000_623_000;
const EXTENSION_KHR_OPACITY_MICROMAP: &std::ffi::CStr = c"VK_KHR_opacity_micromap";
const EXTENSION_KHR_DEVICE_ADDRESS_COMMANDS: &std::ffi::CStr = c"VK_KHR_device_address_commands";
const EXTENSION_KHR_RAY_TRACING_MAINTENANCE_1: &std::ffi::CStr = c"VK_KHR_ray_tracing_maintenance1";

#[repr(C)]
struct OpacityMicromapFeaturesKhr {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    micromap: u32,
}

#[repr(C)]
struct DeviceAddressCommandsFeaturesKhr {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    device_address_commands: u32,
}

#[repr(C)]
struct AccelerationStructureGeometryMicromapDataKhr {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    usage_counts_count: u32,
    p_usage_counts: *const vk::MicromapUsageEXT,
    pp_usage_counts: *const *const vk::MicromapUsageEXT,
    data: vk::DeviceAddress,
    triangle_array: vk::DeviceAddress,
    triangle_array_stride: vk::DeviceSize,
}

#[repr(C)]
struct AccelerationStructureTrianglesOpacityMicromapKhr {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    index_type: i32,
    index_buffer: vk::DeviceAddress,
    index_stride: vk::DeviceSize,
    base_triangle: u32,
    micromap: vk::AccelerationStructureKHR,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DeviceAddressRangeKhr {
    address: vk::DeviceAddress,
    size: vk::DeviceSize,
}

#[repr(C)]
struct AccelerationStructureCreateInfo2Khr {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    create_flags: u32,
    address_range: DeviceAddressRangeKhr,
    address_flags: u32,
    ty: i32,
}

type FnCreateAccelerationStructure2Khr = unsafe extern "system" fn(
    vk::Device,
    *const AccelerationStructureCreateInfo2Khr,
    *const vk::AllocationCallbacks<'_>,
    *mut vk::AccelerationStructureKHR,
) -> vk::Result;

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
            let class_name = wide("lampas-vk-opacity-micromap-khr-probe");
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
            let title = wide("lampas vk opacity micromap khr probe");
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
            || !has_extension(instance, physical, EXTENSION_KHR_OPACITY_MICROMAP)?
            || !has_extension(instance, physical, EXTENSION_KHR_DEVICE_ADDRESS_COMMANDS)?
            || !has_extension(instance, physical, EXTENSION_KHR_RAY_TRACING_MAINTENANCE_1)?
        {
            continue;
        }
        let mut properties = vk::PhysicalDeviceProperties2::default();
        unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
        if properties.properties.api_version < vk::API_VERSION_1_3 {
            continue;
        }
        let vulkan13 = vk::PhysicalDeviceVulkan13Features::default();
        let vulkan12 = vk::PhysicalDeviceVulkan12Features {
            p_next: std::ptr::from_ref(&vulkan13).cast_mut().cast(),
            ..Default::default()
        };
        let maintenance = vk::PhysicalDeviceRayTracingMaintenance1FeaturesKHR {
            p_next: std::ptr::from_ref(&vulkan12).cast_mut().cast(),
            ..Default::default()
        };
        let acceleration = vk::PhysicalDeviceAccelerationStructureFeaturesKHR {
            p_next: std::ptr::from_ref(&maintenance).cast_mut().cast(),
            ..Default::default()
        };
        let address_commands = DeviceAddressCommandsFeaturesKhr {
            s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_DEVICE_ADDRESS_COMMANDS_FEATURES_KHR,
            p_next: std::ptr::from_ref(&acceleration).cast(),
            device_address_commands: 0,
        };
        let opacity = OpacityMicromapFeaturesKhr {
            s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_OPACITY_MICROMAP_FEATURES_KHR,
            p_next: std::ptr::from_ref(&address_commands).cast(),
            micromap: 0,
        };
        let mut features = vk::PhysicalDeviceFeatures2 {
            p_next: std::ptr::from_ref(&opacity).cast_mut().cast(),
            ..Default::default()
        };
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        let supported = acceleration.acceleration_structure == vk::TRUE
            && opacity.micromap == vk::TRUE
            && address_commands.device_address_commands == vk::TRUE
            && maintenance.ray_tracing_maintenance1 == vk::TRUE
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
        "opacity micromap unsupported: no physical device supports VK_KHR_opacity_micromap with VK_KHR_acceleration_structure, VK_KHR_device_address_commands, buffer device addresses and present"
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

fn create_opacity_micromap(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    create2: FnCreateAccelerationStructure2Khr,
    size: u64,
) -> Result<(vk::AccelerationStructureKHR, vk::Buffer, vk::DeviceMemory), String> {
    let size = size.max(1);
    let (buffer, memory, base) = create_address_buffer(
        instance,
        physical,
        device,
        size + 256,
        ACCELERATION_STRUCTURE_STORAGE,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let address = align_up(base, 256);
    let create = AccelerationStructureCreateInfo2Khr {
        s_type: STRUCTURE_TYPE_ACCELERATION_STRUCTURE_CREATE_INFO_2_KHR,
        p_next: std::ptr::null(),
        create_flags: 0,
        address_range: DeviceAddressRangeKhr { address, size },
        address_flags: 0,
        ty: ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR,
    };
    let mut handle = vk::AccelerationStructureKHR::null();
    let result = unsafe { create2(device.handle(), &create, std::ptr::null(), &mut handle) };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkCreateAccelerationStructure2KHR: {result}"));
    }
    Ok((handle, buffer, memory))
}

struct Resources {
    micromap: vk::AccelerationStructureKHR,
    micromap_buffer: vk::Buffer,
    micromap_memory: vk::DeviceMemory,
    compact: vk::AccelerationStructureKHR,
    compact_buffer: vk::Buffer,
    compact_memory: vk::DeviceMemory,
    restored_blas: vk::AccelerationStructureKHR,
    restored_blas_buffer: vk::Buffer,
    restored_blas_memory: vk::DeviceMemory,
    serialized_buffer: vk::Buffer,
    serialized_memory: vk::DeviceMemory,
    serialized_address: vk::DeviceAddress,
    serialized_output_buffer: vk::Buffer,
    serialized_output_memory: vk::DeviceMemory,
    serialized_output_address: vk::DeviceAddress,
    query_pool: vk::QueryPool,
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
    create2: FnCreateAccelerationStructure2Khr,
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
        ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
        256,
    )?;
    let (micromap_triangle_buffer, micromap_triangle_memory, micromap_triangle_address) =
        create_upload_buffer(
            instance,
            physical,
            device,
            triangle_bytes,
            ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
            256,
        )?;
    let micromap_usage = usage_counts();
    let micromap_data = AccelerationStructureGeometryMicromapDataKhr {
        s_type: STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_MICROMAP_DATA_KHR,
        p_next: std::ptr::null(),
        usage_counts_count: micromap_usage.len() as u32,
        p_usage_counts: micromap_usage.as_ptr(),
        pp_usage_counts: std::ptr::null(),
        data: micromap_data_address,
        triangle_array: micromap_triangle_address,
        triangle_array_stride: size_of::<vk::MicromapTriangleEXT>() as u64,
    };
    let mut micromap_geometry = vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::from_raw(GEOMETRY_TYPE_MICROMAP_KHR));
    micromap_geometry.p_next = std::ptr::from_ref(&micromap_data).cast();
    let micromap_geometries = [micromap_geometry];
    let micromap_info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::from_raw(
            ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR,
        ))
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .geometries(&micromap_geometries);
    let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
    unsafe {
        (acceleration.fp().get_acceleration_structure_build_sizes_khr)(
            device.handle(),
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &micromap_info,
            std::ptr::null(),
            &mut sizes,
        );
    }
    let micromap_size = sizes.acceleration_structure_size.max(1);
    let (micromap, micromap_buffer, micromap_memory) =
        create_opacity_micromap(instance, physical, device, create2, micromap_size)?;
    let scratch_alignment = u64::from(
        found
            .acceleration_properties
            .min_acceleration_structure_scratch_offset_alignment
            .max(1),
    );
    let (micromap_scratch_buffer, micromap_scratch_memory, micromap_scratch_base) =
        create_address_buffer(
            instance,
            physical,
            device,
            sizes.build_scratch_size.max(1) + scratch_alignment,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )?;
    let micromap_scratch_address = align_up(micromap_scratch_base, scratch_alignment);
    let query_pool = unsafe {
        device.create_query_pool(
            &vk::QueryPoolCreateInfo::default()
                .query_type(vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR)
                .query_count(1),
            None,
        )
    }
    .map_err(|error| format!("create query pool: {error}"))?;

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
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
        4,
    )?;

    let omm_linkage = AccelerationStructureTrianglesOpacityMicromapKhr {
        s_type: STRUCTURE_TYPE_ACCELERATION_STRUCTURE_TRIANGLES_OPACITY_MICROMAP_KHR,
        p_next: std::ptr::null(),
        index_type: vk::IndexType::UINT32.as_raw(),
        index_buffer: omm_index_address,
        index_stride: 4,
        base_triangle: 0,
        micromap,
    };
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
    let (blas_buffer, blas_memory, _) = create_address_buffer(
        instance,
        physical,
        device,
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
    let (restored_blas_buffer, restored_blas_memory, _) = create_address_buffer(
        instance,
        physical,
        device,
        blas_size,
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let restored_blas_create = vk::AccelerationStructureCreateInfoKHR::default()
        .buffer(restored_blas_buffer)
        .offset(0)
        .size(blas_size)
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL);
    let restored_blas =
        unsafe { acceleration.create_acceleration_structure(&restored_blas_create, None) }
            .map_err(|error| format!("create restored BLAS: {error}"))?;
    let (serialized_buffer, serialized_memory, serialized_base) = create_address_buffer(
        instance,
        physical,
        device,
        blas_size.max(micromap_size) + 256,
        ACCELERATION_STRUCTURE_STORAGE | vk::BufferUsageFlags::STORAGE_BUFFER,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let serialized_address = align_up(serialized_base, 256);
    let (serialized_output_buffer, serialized_output_memory, serialized_output_base) =
        create_address_buffer(
            instance,
            physical,
            device,
            blas_size.max(micromap_size) + 256,
            ACCELERATION_STRUCTURE_STORAGE | vk::BufferUsageFlags::STORAGE_BUFFER,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )?;
    let serialized_output_address = align_up(serialized_output_base, 256);
    let (blas_scratch_buffer, blas_scratch_memory, blas_scratch_base) = create_address_buffer(
        instance,
        physical,
        device,
        blas_sizes.build_scratch_size.max(1) + scratch_alignment,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let blas_scratch_address = align_up(blas_scratch_base, scratch_alignment);
    Ok(Resources {
        micromap,
        micromap_buffer,
        micromap_memory,
        compact: vk::AccelerationStructureKHR::null(),
        compact_buffer: vk::Buffer::null(),
        compact_memory: vk::DeviceMemory::null(),
        restored_blas,
        restored_blas_buffer,
        restored_blas_memory,
        serialized_buffer,
        serialized_memory,
        serialized_address,
        serialized_output_buffer,
        serialized_output_memory,
        serialized_output_address,
        query_pool,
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

fn record_micromap_build(
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    command: vk::CommandBuffer,
    resources: &Resources,
) {
    let micromap_usage = usage_counts();
    let micromap_data = AccelerationStructureGeometryMicromapDataKhr {
        s_type: STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_MICROMAP_DATA_KHR,
        p_next: std::ptr::null(),
        usage_counts_count: micromap_usage.len() as u32,
        p_usage_counts: micromap_usage.as_ptr(),
        pp_usage_counts: std::ptr::null(),
        data: resources.micromap_data_address,
        triangle_array: resources.micromap_triangle_address,
        triangle_array_stride: size_of::<vk::MicromapTriangleEXT>() as u64,
    };
    let mut micromap_geometry = vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::from_raw(GEOMETRY_TYPE_MICROMAP_KHR));
    micromap_geometry.p_next = std::ptr::from_ref(&micromap_data).cast();
    let micromap_geometries = [micromap_geometry];
    let micromap_info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::from_raw(
            ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR,
        ))
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .dst_acceleration_structure(resources.micromap)
        .geometries(&micromap_geometries)
        .scratch_data(vk::DeviceOrHostAddressKHR {
            device_address: resources.micromap_scratch_address,
        });
    let ranges: [*const vk::AccelerationStructureBuildRangeInfoKHR; 1] = [std::ptr::null()];
    unsafe {
        (acceleration.fp().cmd_build_acceleration_structures_khr)(
            command,
            1,
            std::ptr::from_ref(&micromap_info),
            ranges.as_ptr(),
        );
    }
    record_acceleration_barrier(
        device,
        command,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD,
        ACCESS_ACCELERATION_STRUCTURE_WRITE,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD | PIPELINE_STAGE_ACCELERATION_STRUCTURE_COPY,
        ACCESS_ACCELERATION_STRUCTURE_READ,
    );
}

fn record_blas_build(
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    command: vk::CommandBuffer,
    resources: &Resources,
    micromap: vk::AccelerationStructureKHR,
) {
    let omm_linkage = AccelerationStructureTrianglesOpacityMicromapKhr {
        s_type: STRUCTURE_TYPE_ACCELERATION_STRUCTURE_TRIANGLES_OPACITY_MICROMAP_KHR,
        p_next: std::ptr::null(),
        index_type: vk::IndexType::UINT32.as_raw(),
        index_buffer: resources.omm_index_address,
        index_stride: 4,
        base_triangle: 0,
        micromap,
    };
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
    record_acceleration_barrier(
        device,
        command,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD,
        ACCESS_ACCELERATION_STRUCTURE_WRITE,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD | PIPELINE_STAGE_ACCELERATION_STRUCTURE_COPY,
        ACCESS_ACCELERATION_STRUCTURE_READ,
    );
}

fn record_serialize_frame(
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    command: vk::CommandBuffer,
    resources: &Resources,
) {
    record_micromap_build(device, acceleration, command, resources);
    let copy = vk::CopyAccelerationStructureInfoKHR::default()
        .src(resources.micromap)
        .dst(resources.compact)
        .mode(vk::CopyAccelerationStructureModeKHR::COMPACT);
    unsafe {
        acceleration.cmd_copy_acceleration_structure(command, &copy);
    }
    record_acceleration_barrier(
        device,
        command,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_COPY,
        ACCESS_ACCELERATION_STRUCTURE_WRITE,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD,
        ACCESS_ACCELERATION_STRUCTURE_READ,
    );
    record_blas_build(device, acceleration, command, resources, resources.compact);
    let serialize = vk::CopyAccelerationStructureToMemoryInfoKHR::default()
        .src(resources.blas)
        .dst(vk::DeviceOrHostAddressKHR {
            device_address: resources.serialized_address,
        })
        .mode(vk::CopyAccelerationStructureModeKHR::SERIALIZE);
    unsafe {
        acceleration.cmd_copy_acceleration_structure_to_memory(command, &serialize);
    }
}

fn record_deserialize_frame(
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    command: vk::CommandBuffer,
    resources: &Resources,
) {
    record_micromap_build(device, acceleration, command, resources);
    let compact = vk::CopyAccelerationStructureInfoKHR::default()
        .src(resources.micromap)
        .dst(resources.compact)
        .mode(vk::CopyAccelerationStructureModeKHR::COMPACT);
    unsafe {
        acceleration.cmd_copy_acceleration_structure(command, &compact);
    }
    let deserialize = vk::CopyMemoryToAccelerationStructureInfoKHR::default()
        .src(vk::DeviceOrHostAddressConstKHR {
            device_address: resources.serialized_address,
        })
        .dst(resources.restored_blas)
        .mode(vk::CopyAccelerationStructureModeKHR::DESERIALIZE);
    unsafe {
        acceleration.cmd_copy_memory_to_acceleration_structure(command, &deserialize);
    }
    record_acceleration_barrier(
        device,
        command,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_COPY,
        ACCESS_ACCELERATION_STRUCTURE_WRITE | vk::AccessFlags2::TRANSFER_READ,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_COPY | PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD,
        ACCESS_ACCELERATION_STRUCTURE_READ | vk::AccessFlags2::TRANSFER_WRITE,
    );
    record_blas_build(device, acceleration, command, resources, resources.compact);
    let serialize = vk::CopyAccelerationStructureToMemoryInfoKHR::default()
        .src(resources.blas)
        .dst(vk::DeviceOrHostAddressKHR {
            device_address: resources.serialized_output_address,
        })
        .mode(vk::CopyAccelerationStructureModeKHR::SERIALIZE);
    unsafe {
        acceleration.cmd_copy_acceleration_structure_to_memory(command, &serialize);
        device.cmd_reset_query_pool(command, resources.query_pool, 0, 1);
        acceleration.cmd_write_acceleration_structures_properties(
            command,
            &[resources.compact],
            vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR,
            resources.query_pool,
            0,
        );
    }
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-opacity-micromap-khr-probe")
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
    let vulkan13_feature = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    let vulkan12_feature = vk::PhysicalDeviceVulkan12Features {
        p_next: std::ptr::from_ref(&vulkan13_feature).cast_mut().cast(),
        ..vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true)
    };
    let maintenance_feature = vk::PhysicalDeviceRayTracingMaintenance1FeaturesKHR {
        p_next: std::ptr::from_ref(&vulkan12_feature).cast_mut().cast(),
        ..vk::PhysicalDeviceRayTracingMaintenance1FeaturesKHR::default()
            .ray_tracing_maintenance1(true)
    };
    let acceleration_feature = vk::PhysicalDeviceAccelerationStructureFeaturesKHR {
        p_next: std::ptr::from_ref(&maintenance_feature).cast_mut().cast(),
        ..vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default().acceleration_structure(true)
    };
    let address_feature = DeviceAddressCommandsFeaturesKhr {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_DEVICE_ADDRESS_COMMANDS_FEATURES_KHR,
        p_next: std::ptr::from_ref(&acceleration_feature).cast(),
        device_address_commands: 1,
    };
    let opacity_feature = OpacityMicromapFeaturesKhr {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_OPACITY_MICROMAP_FEATURES_KHR,
        p_next: std::ptr::from_ref(&address_feature).cast(),
        micromap: 1,
    };
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        ash::khr::acceleration_structure::NAME.as_ptr(),
        ash::khr::deferred_host_operations::NAME.as_ptr(),
        EXTENSION_KHR_DEVICE_ADDRESS_COMMANDS.as_ptr(),
        EXTENSION_KHR_OPACITY_MICROMAP.as_ptr(),
        EXTENSION_KHR_RAY_TRACING_MAINTENANCE_1.as_ptr(),
    ];
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions);
    device_create.p_next = std::ptr::from_ref(&opacity_feature).cast_mut().cast();
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let acceleration_device = ash::khr::acceleration_structure::Device::new(&instance, &device);
    let create2_pointer = unsafe {
        instance.get_device_proc_addr(
            device.handle(),
            c"vkCreateAccelerationStructure2KHR".as_ptr(),
        )
    }
    .ok_or_else(|| "vkCreateAccelerationStructure2KHR unavailable".to_owned())?;
    let create2: FnCreateAccelerationStructure2Khr =
        unsafe { std::mem::transmute(create2_pointer) };
    let mut resources = create_resources(
        &instance,
        found.physical,
        &device,
        &acceleration_device,
        create2,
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
    unsafe {
        device
            .reset_command_pool(pool, vk::CommandPoolResetFlags::empty())
            .map_err(|error| format!("reset setup pool: {error}"))?;
        device
            .begin_command_buffer(
                command,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .map_err(|error| format!("begin setup command buffer: {error}"))?;
        record_micromap_build(&device, &acceleration_device, command, &resources);
        device.cmd_reset_query_pool(command, resources.query_pool, 0, 1);
        acceleration_device.cmd_write_acceleration_structures_properties(
            command,
            &[resources.micromap],
            vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR,
            resources.query_pool,
            0,
        );
        device
            .end_command_buffer(command)
            .map_err(|error| format!("end setup command buffer: {error}"))?;
        let submit = vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&command));
        device
            .queue_submit(queue, &[submit], vk::Fence::null())
            .map_err(|error| format!("submit setup: {error}"))?;
        device
            .queue_wait_idle(queue)
            .map_err(|error| format!("wait setup: {error}"))?;
        let mut compacted_size = [0u64];
        let result = device.get_query_pool_results(
            resources.query_pool,
            0,
            &mut compacted_size,
            vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
        );
        if result.is_err() || compacted_size[0] == 0 {
            return Err(format!(
                "compacted size query failed: {result:?}, size {}",
                compacted_size[0]
            ));
        }
        let (compact, compact_buffer, compact_memory) = create_opacity_micromap(
            &instance,
            found.physical,
            &device,
            create2,
            compacted_size[0],
        )?;
        resources.compact = compact;
        resources.compact_buffer = compact_buffer;
        resources.compact_memory = compact_memory;
    }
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
            if first_frame {
                record_serialize_frame(&device, &acceleration_device, command, &resources);
            } else {
                record_deserialize_frame(&device, &acceleration_device, command, &resources);
            }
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
            device
                .queue_wait_idle(queue)
                .map_err(|error| format!("queue idle: {error}"))?;
            if !first_frame {
                let mut compacted_size = [0u64];
                let result = device.get_query_pool_results(
                    resources.query_pool,
                    0,
                    &mut compacted_size,
                    vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
                );
                if result.is_err() || compacted_size[0] == 0 {
                    return Err(format!(
                        "frame compacted size query failed: {result:?}, size {}",
                        compacted_size[0]
                    ));
                }
            }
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
        acceleration_device.destroy_acceleration_structure(resources.restored_blas, None);
        acceleration_device.destroy_acceleration_structure(resources.compact, None);
        acceleration_device.destroy_acceleration_structure(resources.micromap, None);
        device.destroy_query_pool(resources.query_pool, None);
        device.destroy_buffer(resources.serialized_buffer, None);
        device.free_memory(resources.serialized_memory, None);
        device.destroy_buffer(resources.serialized_output_buffer, None);
        device.free_memory(resources.serialized_output_memory, None);
        device.destroy_buffer(resources.restored_blas_buffer, None);
        device.free_memory(resources.restored_blas_memory, None);
        device.destroy_buffer(resources.compact_buffer, None);
        device.free_memory(resources.compact_memory, None);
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
