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
const PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD: vk::PipelineStageFlags2 =
    vk::PipelineStageFlags2::from_raw(1 << 25);
const ACCESS_ACCELERATION_STRUCTURE_READ: vk::AccessFlags2 = vk::AccessFlags2::from_raw(1 << 21);
const ACCESS_ACCELERATION_STRUCTURE_WRITE: vk::AccessFlags2 = vk::AccessFlags2::from_raw(1 << 22);
const STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_LINEAR_SWEPT_SPHERES_FEATURES_NV: i32 =
    1_000_429_008;
const STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_LINEAR_SWEPT_SPHERES_DATA_NV: i32 =
    1_000_429_009;
const STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_SPHERES_DATA_NV: i32 = 1_000_429_010;
const GEOMETRY_TYPE_SPHERES_NV: i32 = 1_000_429_004;
const GEOMETRY_TYPE_LINEAR_SWEPT_SPHERES_NV: i32 = 1_000_429_005;
const EXTENSION_NV_RAY_TRACING_LINEAR_SWEPT_SPHERES: &std::ffi::CStr =
    c"VK_NV_ray_tracing_linear_swept_spheres";

#[repr(C)]
struct LssFeaturesNv {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    spheres: u32,
    linear_swept_spheres: u32,
}

#[repr(C)]
struct AccelerationStructureGeometrySpheresDataNv {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    vertex_format: i32,
    vertex_data: vk::DeviceAddress,
    vertex_stride: vk::DeviceSize,
    radius_format: i32,
    radius_data: vk::DeviceAddress,
    radius_stride: vk::DeviceSize,
    index_type: i32,
    index_data: vk::DeviceAddress,
    index_stride: vk::DeviceSize,
}

#[repr(C)]
struct AccelerationStructureGeometryLinearSweptSpheresDataNv {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    vertex_format: i32,
    vertex_data: vk::DeviceAddress,
    vertex_stride: vk::DeviceSize,
    radius_format: i32,
    radius_data: vk::DeviceAddress,
    radius_stride: vk::DeviceSize,
    index_type: i32,
    index_data: vk::DeviceAddress,
    index_stride: vk::DeviceSize,
    indexing_mode: i32,
    end_caps_mode: i32,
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
            let class_name = wide("lampas-vk-ray-tracing-lss-probe");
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
            let title = wide("lampas vk ray tracing lss probe");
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
            || !has_extension(instance, physical, ash::khr::ray_tracing_pipeline::NAME)?
            || !has_extension(instance, physical, ash::khr::deferred_host_operations::NAME)?
            || !has_extension(
                instance,
                physical,
                EXTENSION_NV_RAY_TRACING_LINEAR_SWEPT_SPHERES,
            )?
        {
            continue;
        }
        let mut properties = vk::PhysicalDeviceProperties2::default();
        unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
        if properties.properties.api_version < vk::API_VERSION_1_3 {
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
        let ray_tracing = vk::PhysicalDeviceRayTracingPipelineFeaturesKHR {
            p_next: std::ptr::from_ref(&acceleration).cast_mut().cast(),
            ..vk::PhysicalDeviceRayTracingPipelineFeaturesKHR::default().ray_tracing_pipeline(true)
        };
        let lss = LssFeaturesNv {
            s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_LINEAR_SWEPT_SPHERES_FEATURES_NV,
            p_next: std::ptr::from_ref(&ray_tracing).cast(),
            spheres: 0,
            linear_swept_spheres: 0,
        };
        let mut features = vk::PhysicalDeviceFeatures2 {
            p_next: std::ptr::from_ref(&lss).cast_mut().cast(),
            ..Default::default()
        };
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        if acceleration.acceleration_structure != vk::TRUE
            || ray_tracing.ray_tracing_pipeline != vk::TRUE
            || lss.spheres != vk::TRUE
            || lss.linear_swept_spheres != vk::TRUE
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
        "linear swept spheres unsupported: no physical device supports VK_NV_ray_tracing_linear_swept_spheres with sphere and LSS primitives, VK_KHR_acceleration_structure, buffer device addresses and present"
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

fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn u16_bytes(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

struct Blas {
    handle: vk::AccelerationStructureKHR,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    scratch_buffer: vk::Buffer,
    scratch_memory: vk::DeviceMemory,
    scratch_address: vk::DeviceAddress,
}

struct Resources {
    spheres: Blas,
    lss: Blas,
    sphere_vertex_buffer: vk::Buffer,
    sphere_vertex_memory: vk::DeviceMemory,
    sphere_vertex_address: vk::DeviceAddress,
    sphere_radius_buffer: vk::Buffer,
    sphere_radius_memory: vk::DeviceMemory,
    sphere_radius_address: vk::DeviceAddress,
    sphere_index_buffer: vk::Buffer,
    sphere_index_memory: vk::DeviceMemory,
    sphere_index_address: vk::DeviceAddress,
    lss_vertex_buffer: vk::Buffer,
    lss_vertex_memory: vk::DeviceMemory,
    lss_vertex_address: vk::DeviceAddress,
    lss_radius_buffer: vk::Buffer,
    lss_radius_memory: vk::DeviceMemory,
    lss_radius_address: vk::DeviceAddress,
    lss_list_index_buffer: vk::Buffer,
    lss_list_index_memory: vk::DeviceMemory,
    lss_list_index_address: vk::DeviceAddress,
    lss_successive_index_buffer: vk::Buffer,
    lss_successive_index_memory: vk::DeviceMemory,
    lss_successive_index_address: vk::DeviceAddress,
}

fn create_blas(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    scratch_alignment: u64,
    geometries: &[vk::AccelerationStructureGeometryKHR<'_>],
    counts: &[u32],
) -> Result<Blas, String> {
    let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .geometries(geometries);
    let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
    unsafe {
        acceleration.get_acceleration_structure_build_sizes(
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &info,
            counts,
            &mut sizes,
        )
    };
    let size = sizes.acceleration_structure_size.max(1);
    let (buffer, memory, _) = create_address_buffer(
        instance,
        physical,
        device,
        size,
        ACCELERATION_STRUCTURE_STORAGE,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let create = vk::AccelerationStructureCreateInfoKHR::default()
        .buffer(buffer)
        .offset(0)
        .size(size)
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL);
    let handle = unsafe { acceleration.create_acceleration_structure(&create, None) }
        .map_err(|error| format!("create bottom-level acceleration structure: {error}"))?;
    let (scratch_buffer, scratch_memory, scratch_base) = create_address_buffer(
        instance,
        physical,
        device,
        sizes.build_scratch_size.max(1) + scratch_alignment,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let scratch_address = align_up(scratch_base, scratch_alignment);
    Ok(Blas {
        handle,
        buffer,
        memory,
        scratch_buffer,
        scratch_memory,
        scratch_address,
    })
}

fn spheres_data(
    vertex_address: vk::DeviceAddress,
    radius_address: vk::DeviceAddress,
    index_address: vk::DeviceAddress,
) -> AccelerationStructureGeometrySpheresDataNv {
    AccelerationStructureGeometrySpheresDataNv {
        s_type: STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_SPHERES_DATA_NV,
        p_next: std::ptr::null(),
        vertex_format: vk::Format::R32G32B32_SFLOAT.as_raw(),
        vertex_data: vertex_address,
        vertex_stride: 12,
        radius_format: vk::Format::R32_SFLOAT.as_raw(),
        radius_data: radius_address,
        radius_stride: 4,
        index_type: vk::IndexType::UINT16.as_raw(),
        index_data: index_address,
        index_stride: 2,
    }
}

fn lss_data(
    vertex_address: vk::DeviceAddress,
    radius_address: vk::DeviceAddress,
    list_index_address: vk::DeviceAddress,
    successive_index_address: vk::DeviceAddress,
) -> [AccelerationStructureGeometryLinearSweptSpheresDataNv; 2] {
    [
        AccelerationStructureGeometryLinearSweptSpheresDataNv {
            s_type: STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_LINEAR_SWEPT_SPHERES_DATA_NV,
            p_next: std::ptr::null(),
            vertex_format: vk::Format::R32G32B32_SFLOAT.as_raw(),
            vertex_data: vertex_address,
            vertex_stride: 12,
            radius_format: vk::Format::R32_SFLOAT.as_raw(),
            radius_data: radius_address,
            radius_stride: 4,
            index_type: vk::IndexType::UINT16.as_raw(),
            index_data: list_index_address,
            index_stride: 2,
            indexing_mode: 0,
            end_caps_mode: 1,
        },
        AccelerationStructureGeometryLinearSweptSpheresDataNv {
            s_type: STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_LINEAR_SWEPT_SPHERES_DATA_NV,
            p_next: std::ptr::null(),
            vertex_format: vk::Format::R32G32B32_SFLOAT.as_raw(),
            vertex_data: vertex_address,
            vertex_stride: 12,
            radius_format: vk::Format::R32_SFLOAT.as_raw(),
            radius_data: radius_address,
            radius_stride: 4,
            index_type: vk::IndexType::UINT16.as_raw(),
            index_data: successive_index_address,
            index_stride: 2,
            indexing_mode: 1,
            end_caps_mode: 1,
        },
    ]
}

fn build_geometry<'a>(
    data: &'a AccelerationStructureGeometrySpheresDataNv,
    lss: &'a [AccelerationStructureGeometryLinearSweptSpheresDataNv; 2],
) -> (
    vk::AccelerationStructureGeometryKHR<'a>,
    [vk::AccelerationStructureGeometryKHR<'a>; 2],
) {
    let mut sphere = vk::AccelerationStructureGeometryKHR::default()
        .flags(vk::GeometryFlagsKHR::empty())
        .geometry_type(vk::GeometryTypeKHR::from_raw(GEOMETRY_TYPE_SPHERES_NV));
    sphere.p_next = std::ptr::from_ref(data).cast();
    let mut list = vk::AccelerationStructureGeometryKHR::default()
        .flags(vk::GeometryFlagsKHR::empty())
        .geometry_type(vk::GeometryTypeKHR::from_raw(
            GEOMETRY_TYPE_LINEAR_SWEPT_SPHERES_NV,
        ));
    list.p_next = std::ptr::from_ref(&lss[0]).cast();
    let mut successive = vk::AccelerationStructureGeometryKHR::default()
        .flags(vk::GeometryFlagsKHR::empty())
        .geometry_type(vk::GeometryTypeKHR::from_raw(
            GEOMETRY_TYPE_LINEAR_SWEPT_SPHERES_NV,
        ));
    successive.p_next = std::ptr::from_ref(&lss[1]).cast();
    (sphere, [list, successive])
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
    let sphere_vertices = [-1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
    let (sphere_vertex_buffer, sphere_vertex_memory, sphere_vertex_address) = create_upload_buffer(
        instance,
        physical,
        device,
        &f32_bytes(&sphere_vertices),
        ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
        16,
    )?;
    let sphere_radii = [0.25f32, 0.5];
    let (sphere_radius_buffer, sphere_radius_memory, sphere_radius_address) = create_upload_buffer(
        instance,
        physical,
        device,
        &f32_bytes(&sphere_radii),
        ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
        4,
    )?;
    let sphere_indices = [0u16, 1];
    let (sphere_index_buffer, sphere_index_memory, sphere_index_address) = create_upload_buffer(
        instance,
        physical,
        device,
        &u16_bytes(&sphere_indices),
        ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
        2,
    )?;
    let lss_vertices = [
        -1.0f32, -1.0, 0.0, 1.0, 1.0, 0.0, -1.0, 1.0, 0.0, 1.0, -1.0, 0.0,
    ];
    let (lss_vertex_buffer, lss_vertex_memory, lss_vertex_address) = create_upload_buffer(
        instance,
        physical,
        device,
        &f32_bytes(&lss_vertices),
        ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
        16,
    )?;
    let lss_radii = [0.1f32, 0.2, 0.15, 0.25];
    let (lss_radius_buffer, lss_radius_memory, lss_radius_address) = create_upload_buffer(
        instance,
        physical,
        device,
        &f32_bytes(&lss_radii),
        ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
        4,
    )?;
    let lss_list_indices = [0u16, 1, 2, 3];
    let (lss_list_index_buffer, lss_list_index_memory, lss_list_index_address) =
        create_upload_buffer(
            instance,
            physical,
            device,
            &u16_bytes(&lss_list_indices),
            ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
            2,
        )?;
    let lss_successive_indices = [0u16, 2];
    let (lss_successive_index_buffer, lss_successive_index_memory, lss_successive_index_address) =
        create_upload_buffer(
            instance,
            physical,
            device,
            &u16_bytes(&lss_successive_indices),
            ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
            2,
        )?;

    let sphere_data = spheres_data(
        sphere_vertex_address,
        sphere_radius_address,
        sphere_index_address,
    );
    let lss_data = lss_data(
        lss_vertex_address,
        lss_radius_address,
        lss_list_index_address,
        lss_successive_index_address,
    );
    let (sphere_geometry, lss_geometries) = build_geometry(&sphere_data, &lss_data);
    let spheres = create_blas(
        instance,
        physical,
        device,
        acceleration,
        scratch_alignment,
        &[sphere_geometry],
        &[2],
    )?;
    let lss = create_blas(
        instance,
        physical,
        device,
        acceleration,
        scratch_alignment,
        &lss_geometries,
        &[2, 2],
    )?;
    Ok(Resources {
        spheres,
        lss,
        sphere_vertex_buffer,
        sphere_vertex_memory,
        sphere_vertex_address,
        sphere_radius_buffer,
        sphere_radius_memory,
        sphere_radius_address,
        sphere_index_buffer,
        sphere_index_memory,
        sphere_index_address,
        lss_vertex_buffer,
        lss_vertex_memory,
        lss_vertex_address,
        lss_radius_buffer,
        lss_radius_memory,
        lss_radius_address,
        lss_list_index_buffer,
        lss_list_index_memory,
        lss_list_index_address,
        lss_successive_index_buffer,
        lss_successive_index_memory,
        lss_successive_index_address,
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

fn record_acceleration_builds(
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    command: vk::CommandBuffer,
    resources: &Resources,
) {
    let sphere_data = spheres_data(
        resources.sphere_vertex_address,
        resources.sphere_radius_address,
        resources.sphere_index_address,
    );
    let lss_data = lss_data(
        resources.lss_vertex_address,
        resources.lss_radius_address,
        resources.lss_list_index_address,
        resources.lss_successive_index_address,
    );
    let (sphere_geometry, lss_geometries) = build_geometry(&sphere_data, &lss_data);
    let spheres_geometry = [sphere_geometry];
    let spheres_info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .dst_acceleration_structure(resources.spheres.handle)
        .geometries(&spheres_geometry)
        .scratch_data(vk::DeviceOrHostAddressKHR {
            device_address: resources.spheres.scratch_address,
        });
    let lss_info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .dst_acceleration_structure(resources.lss.handle)
        .geometries(&lss_geometries)
        .scratch_data(vk::DeviceOrHostAddressKHR {
            device_address: resources.lss.scratch_address,
        });
    let spheres_range = [vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(2)];
    let lss_ranges = [
        vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(2),
        vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(2),
    ];
    record_acceleration_barrier(
        device,
        command,
        vk::PipelineStageFlags2::HOST,
        vk::AccessFlags2::HOST_WRITE,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD,
        ACCESS_ACCELERATION_STRUCTURE_READ,
    );
    unsafe {
        acceleration.cmd_build_acceleration_structures(
            command,
            &[spheres_info, lss_info],
            &[&spheres_range[..], &lss_ranges[..]],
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
        .application_name(c"lampas-vk-ray-tracing-lss-probe")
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
    let acceleration_feature = vk::PhysicalDeviceAccelerationStructureFeaturesKHR {
        p_next: std::ptr::from_ref(&vulkan12_feature).cast_mut().cast(),
        ..vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default().acceleration_structure(true)
    };
    let ray_tracing_feature = vk::PhysicalDeviceRayTracingPipelineFeaturesKHR {
        p_next: std::ptr::from_ref(&acceleration_feature).cast_mut().cast(),
        ..vk::PhysicalDeviceRayTracingPipelineFeaturesKHR::default().ray_tracing_pipeline(true)
    };
    let lss_feature = LssFeaturesNv {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_LINEAR_SWEPT_SPHERES_FEATURES_NV,
        p_next: std::ptr::from_ref(&ray_tracing_feature).cast(),
        spheres: 1,
        linear_swept_spheres: 1,
    };
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        ash::khr::acceleration_structure::NAME.as_ptr(),
        ash::khr::ray_tracing_pipeline::NAME.as_ptr(),
        ash::khr::deferred_host_operations::NAME.as_ptr(),
        EXTENSION_NV_RAY_TRACING_LINEAR_SWEPT_SPHERES.as_ptr(),
    ];
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions);
    device_create.p_next = std::ptr::from_ref(&lss_feature).cast_mut().cast();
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
            record_acceleration_builds(&device, &acceleration_device, command, &resources);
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
        for blas in [&resources.spheres, &resources.lss] {
            acceleration_device.destroy_acceleration_structure(blas.handle, None);
            device.destroy_buffer(blas.buffer, None);
            device.free_memory(blas.memory, None);
            device.destroy_buffer(blas.scratch_buffer, None);
            device.free_memory(blas.scratch_memory, None);
        }
        for (buffer, memory) in [
            (
                resources.sphere_vertex_buffer,
                resources.sphere_vertex_memory,
            ),
            (
                resources.sphere_radius_buffer,
                resources.sphere_radius_memory,
            ),
            (resources.sphere_index_buffer, resources.sphere_index_memory),
            (resources.lss_vertex_buffer, resources.lss_vertex_memory),
            (resources.lss_radius_buffer, resources.lss_radius_memory),
            (
                resources.lss_list_index_buffer,
                resources.lss_list_index_memory,
            ),
            (
                resources.lss_successive_index_buffer,
                resources.lss_successive_index_memory,
            ),
        ] {
            device.destroy_buffer(buffer, None);
            device.free_memory(memory, None);
        }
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
