#![cfg(target_os = "windows")]

use std::ffi::CStr;
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;
use ash::vk::Handle;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);
static FIRST_DEFERRED: AtomicBool = AtomicBool::new(false);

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
            let class_name = wide("lampas-vk-ray-tracing-probe");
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
            let title = wide("lampas vk ray tracing probe");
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
    properties: vk::PhysicalDeviceRayTracingPipelinePropertiesKHR<'static>,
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
            || !has_extension(instance, physical, ash::khr::ray_tracing_pipeline::NAME)?
            || !has_extension(instance, physical, ash::khr::acceleration_structure::NAME)?
            || !has_extension(instance, physical, ash::khr::deferred_host_operations::NAME)?
            || !has_extension(instance, physical, vk::KHR_PIPELINE_LIBRARY_NAME)?
        {
            continue;
        }
        let mut acceleration = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
        let mut ray_tracing = vk::PhysicalDeviceRayTracingPipelineFeaturesKHR::default();
        let mut vulkan12 = vk::PhysicalDeviceVulkan12Features::default();
        let shader_int64 = {
            let mut features = vk::PhysicalDeviceFeatures2::default()
                .push_next(&mut acceleration)
                .push_next(&mut ray_tracing)
                .push_next(&mut vulkan12);
            unsafe { instance.get_physical_device_features2(physical, &mut features) };
            features.features.shader_int64 == vk::TRUE
        };
        let supported = acceleration.acceleration_structure == vk::TRUE
            && ray_tracing.ray_tracing_pipeline == vk::TRUE
            && vulkan12.buffer_device_address == vk::TRUE
            && shader_int64;
        if !supported {
            continue;
        }
        let mut properties = vk::PhysicalDeviceRayTracingPipelinePropertiesKHR::default();
        let mut acceleration_properties =
            vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default();
        let mut properties2 = vk::PhysicalDeviceProperties2::default()
            .push_next(&mut properties)
            .push_next(&mut acceleration_properties);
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
                    properties,
                    acceleration_properties,
                });
            }
        }
    }
    Err(
        "ray tracing unsupported: no physical device supports VK_KHR_ray_tracing_pipeline with buffer device addresses and present"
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
    let pointer = unsafe {
        device.map_memory(
            memory,
            offset,
            bytes.len() as u64,
            vk::MemoryMapFlags::empty(),
        )
    }
    .map_err(|error| format!("map memory: {error}"))?;
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len());
        device.unmap_memory(memory);
    }
    Ok(())
}

fn read_spirv(directory: &std::path::Path, name: &str) -> Result<Vec<u32>, String> {
    let path = directory.join(format!("{name}.spv"));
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

struct AccelerationResources {
    blas: vk::AccelerationStructureKHR,
    aabb_blas: vk::AccelerationStructureKHR,
    tlas: vk::AccelerationStructureKHR,
    blas_buffer: vk::Buffer,
    blas_memory: vk::DeviceMemory,
    aabb_blas_buffer: vk::Buffer,
    aabb_blas_memory: vk::DeviceMemory,
    tlas_buffer: vk::Buffer,
    tlas_memory: vk::DeviceMemory,
    vertex_buffer: vk::Buffer,
    vertex_memory: vk::DeviceMemory,
    vertex_address: vk::DeviceAddress,
    box_buffer: vk::Buffer,
    box_memory: vk::DeviceMemory,
    box_address: vk::DeviceAddress,
    instance_buffer: vk::Buffer,
    instance_memory: vk::DeviceMemory,
    instance_address: vk::DeviceAddress,
    scratch_buffer: vk::Buffer,
    scratch_memory: vk::DeviceMemory,
    scratch_address: vk::DeviceAddress,
}

fn create_bottom_level(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    geometry: &[vk::AccelerationStructureGeometryKHR<'_>],
    label: &str,
) -> Result<
    (
        vk::AccelerationStructureKHR,
        vk::Buffer,
        vk::DeviceMemory,
        vk::DeviceAddress,
        u64,
    ),
    String,
> {
    let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .geometries(geometry);
    let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
    unsafe {
        acceleration.get_acceleration_structure_build_sizes(
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &info,
            &[1],
            &mut sizes,
        )
    };
    let (buffer, memory, _) = create_address_buffer(
        instance,
        physical,
        device,
        sizes.acceleration_structure_size.max(1),
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let create = vk::AccelerationStructureCreateInfoKHR::default()
        .buffer(buffer)
        .offset(0)
        .size(sizes.acceleration_structure_size.max(1))
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL);
    let structure = unsafe { acceleration.create_acceleration_structure(&create, None) }
        .map_err(|error| format!("create {label} BLAS: {error}"))?;
    let address = unsafe {
        acceleration.get_acceleration_structure_device_address(
            &vk::AccelerationStructureDeviceAddressInfoKHR::default()
                .acceleration_structure(structure),
        )
    };
    Ok((structure, buffer, memory, address, sizes.build_scratch_size))
}

fn create_acceleration_resources(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    found: &Found,
) -> Result<AccelerationResources, String> {
    let vertices: [[f32; 3]; 3] = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]];
    let vertex_bytes: Vec<u8> = vertices
        .iter()
        .flat_map(|vertex| vertex.iter().flat_map(|value| value.to_le_bytes()))
        .collect();
    let (vertex_buffer, vertex_memory, vertex_address) = create_address_buffer(
        instance,
        physical,
        device,
        vertex_bytes.len() as u64,
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    write_mapped(device, vertex_memory, 0, &vertex_bytes)?;

    let triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
        .vertex_format(vk::Format::R32G32B32_SFLOAT)
        .vertex_data(vk::DeviceOrHostAddressConstKHR {
            device_address: vertex_address,
        })
        .vertex_stride(12)
        .max_vertex(2)
        .index_type(vk::IndexType::from_raw(1_000_165_000));
    let blas_geometry = [vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
        .geometry(vk::AccelerationStructureGeometryDataKHR { triangles })];
    let (blas, blas_buffer, blas_memory, blas_address, blas_scratch) = create_bottom_level(
        instance,
        physical,
        device,
        acceleration,
        &blas_geometry,
        "triangle",
    )?;

    let bounds: [f32; 6] = [-0.25, -0.25, -0.25, 0.25, 0.25, 0.25];
    let box_bytes: Vec<u8> = bounds
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let (box_buffer, box_memory, box_address) = create_address_buffer(
        instance,
        physical,
        device,
        box_bytes.len() as u64,
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    write_mapped(device, box_memory, 0, &box_bytes)?;
    let aabbs = vk::AccelerationStructureGeometryAabbsDataKHR::default()
        .data(vk::DeviceOrHostAddressConstKHR {
            device_address: box_address,
        })
        .stride(size_of::<[f32; 6]>() as u64);
    let aabb_geometry = [vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::AABBS)
        .geometry(vk::AccelerationStructureGeometryDataKHR { aabbs })];
    let (aabb_blas, aabb_blas_buffer, aabb_blas_memory, aabb_blas_address, aabb_scratch) =
        create_bottom_level(
            instance,
            physical,
            device,
            acceleration,
            &aabb_geometry,
            "AABB",
        )?;

    let transform = |x: f32, y: f32| vk::TransformMatrixKHR {
        matrix: [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, y, 0.0, 0.0, 1.0, 0.0],
    };
    let instance_desc = |transform, id, offset, structure: vk::DeviceAddress| {
        vk::AccelerationStructureInstanceKHR {
            transform,
            instance_custom_index_and_mask: vk::Packed24_8::new(id, 0xff),
            instance_shader_binding_table_record_offset_and_flags: vk::Packed24_8::new(offset, 0),
            acceleration_structure_reference: vk::AccelerationStructureReferenceKHR {
                device_handle: structure,
            },
        }
    };
    let instances_data = [
        instance_desc(transform(-1.5, 0.0), 0, 0, blas_address),
        instance_desc(transform(1.5, 0.0), 1, 1, blas_address),
        instance_desc(transform(0.0, 4.0), 2, 2, aabb_blas_address),
        instance_desc(transform(3.0, 4.0), 3, 3, aabb_blas_address),
    ];
    let instance_bytes = unsafe {
        std::slice::from_raw_parts(
            instances_data.as_ptr() as *const u8,
            size_of::<vk::AccelerationStructureInstanceKHR>() * instances_data.len(),
        )
    };
    let (instance_buffer, instance_memory, instance_address) = create_address_buffer(
        instance,
        physical,
        device,
        instance_bytes.len() as u64,
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    write_mapped(device, instance_memory, 0, instance_bytes)?;

    let instances = vk::AccelerationStructureGeometryInstancesDataKHR::default()
        .array_of_pointers(false)
        .data(vk::DeviceOrHostAddressConstKHR {
            device_address: instance_address,
        });
    let tlas_geometry = [vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::INSTANCES)
        .geometry(vk::AccelerationStructureGeometryDataKHR { instances })];
    let tlas_info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .geometries(&tlas_geometry);
    let mut tlas_sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
    unsafe {
        acceleration.get_acceleration_structure_build_sizes(
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &tlas_info,
            &[4],
            &mut tlas_sizes,
        )
    };
    let (tlas_buffer, tlas_memory, _) = create_address_buffer(
        instance,
        physical,
        device,
        tlas_sizes.acceleration_structure_size.max(1),
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let tlas_create = vk::AccelerationStructureCreateInfoKHR::default()
        .buffer(tlas_buffer)
        .offset(0)
        .size(tlas_sizes.acceleration_structure_size.max(1))
        .ty(vk::AccelerationStructureTypeKHR::TOP_LEVEL);
    let tlas = unsafe { acceleration.create_acceleration_structure(&tlas_create, None) }
        .map_err(|error| format!("create TLAS: {error}"))?;

    let scratch_alignment = u64::from(
        found
            .acceleration_properties
            .min_acceleration_structure_scratch_offset_alignment
            .max(1),
    );
    let scratch_size = blas_scratch
        .max(aabb_scratch)
        .max(tlas_sizes.build_scratch_size)
        .max(1);
    let (scratch_buffer, scratch_memory, scratch_base) = create_address_buffer(
        instance,
        physical,
        device,
        scratch_size + scratch_alignment,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let scratch_address = align_up(scratch_base, scratch_alignment);
    Ok(AccelerationResources {
        blas,
        aabb_blas,
        tlas,
        blas_buffer,
        blas_memory,
        aabb_blas_buffer,
        aabb_blas_memory,
        tlas_buffer,
        tlas_memory,
        vertex_buffer,
        vertex_memory,
        vertex_address,
        box_buffer,
        box_memory,
        box_address,
        instance_buffer,
        instance_memory,
        instance_address,
        scratch_buffer,
        scratch_memory,
        scratch_address,
    })
}

fn record_acceleration_builds(
    device: &ash::Device,
    acceleration: &ash::khr::acceleration_structure::Device,
    command: vk::CommandBuffer,
    resources: &AccelerationResources,
) {
    let barrier =
        |src: vk::AccessFlags, dst: vk::AccessFlags, dst_stage: vk::PipelineStageFlags| {
            let memory = vk::MemoryBarrier::default()
                .src_access_mask(src)
                .dst_access_mask(dst);
            unsafe {
                device.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR,
                    dst_stage,
                    vk::DependencyFlags::empty(),
                    &[memory],
                    &[],
                    &[],
                );
            }
        };
    let triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
        .vertex_format(vk::Format::R32G32B32_SFLOAT)
        .vertex_data(vk::DeviceOrHostAddressConstKHR {
            device_address: resources.vertex_address,
        })
        .vertex_stride(12)
        .max_vertex(2)
        .index_type(vk::IndexType::from_raw(1_000_165_000));
    let blas_geometry = [vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
        .geometry(vk::AccelerationStructureGeometryDataKHR { triangles })];
    let blas_info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .dst_acceleration_structure(resources.blas)
        .geometries(&blas_geometry)
        .scratch_data(vk::DeviceOrHostAddressKHR {
            device_address: resources.scratch_address,
        });
    let blas_range = vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(1);
    unsafe {
        acceleration.cmd_build_acceleration_structures(command, &[blas_info], &[&[blas_range]]);
    }
    barrier(
        vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR,
        vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR,
        vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR,
    );
    let aabbs = vk::AccelerationStructureGeometryAabbsDataKHR::default()
        .data(vk::DeviceOrHostAddressConstKHR {
            device_address: resources.box_address,
        })
        .stride(size_of::<[f32; 6]>() as u64);
    let aabb_geometry = [vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::AABBS)
        .geometry(vk::AccelerationStructureGeometryDataKHR { aabbs })];
    let aabb_info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .dst_acceleration_structure(resources.aabb_blas)
        .geometries(&aabb_geometry)
        .scratch_data(vk::DeviceOrHostAddressKHR {
            device_address: resources.scratch_address,
        });
    unsafe {
        acceleration.cmd_build_acceleration_structures(command, &[aabb_info], &[&[blas_range]]);
    }
    barrier(
        vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR,
        vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR,
        vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR,
    );
    let instances = vk::AccelerationStructureGeometryInstancesDataKHR::default()
        .array_of_pointers(false)
        .data(vk::DeviceOrHostAddressConstKHR {
            device_address: resources.instance_address,
        });
    let tlas_geometry = [vk::AccelerationStructureGeometryKHR::default()
        .geometry_type(vk::GeometryTypeKHR::INSTANCES)
        .geometry(vk::AccelerationStructureGeometryDataKHR { instances })];
    let tlas_info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
        .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
        .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
        .dst_acceleration_structure(resources.tlas)
        .geometries(&tlas_geometry)
        .scratch_data(vk::DeviceOrHostAddressKHR {
            device_address: resources.scratch_address,
        });
    let tlas_range = vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(4);
    unsafe {
        acceleration.cmd_build_acceleration_structures(command, &[tlas_info], &[&[tlas_range]]);
    }
    barrier(
        vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR,
        vk::AccessFlags::ACCELERATION_STRUCTURE_READ_KHR,
        vk::PipelineStageFlags::RAY_TRACING_SHADER_KHR,
    );
}

struct SbtGroups<'a> {
    raygen: usize,
    miss: &'a [usize],
    hit: &'a [usize],
    callable: usize,
}

fn create_sbt(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    handles: &[u8],
    handle_size: usize,
    properties: &vk::PhysicalDeviceRayTracingPipelinePropertiesKHR<'_>,
    groups: SbtGroups<'_>,
) -> Result<
    (
        vk::Buffer,
        vk::DeviceMemory,
        [vk::StridedDeviceAddressRegionKHR; 4],
    ),
    String,
> {
    let base_alignment = u64::from(properties.shader_group_base_alignment.max(1));
    let handle_alignment = u64::from(properties.shader_group_handle_alignment.max(1));
    let record_size = align_up(handle_size as u64, handle_alignment);
    let raygen_offset = 0u64;
    let miss_offset = align_up(record_size, base_alignment);
    let hit_offset = align_up(
        miss_offset + record_size * groups.miss.len() as u64,
        base_alignment,
    );
    let callable_offset = align_up(
        hit_offset + record_size * groups.hit.len() as u64,
        base_alignment,
    );
    let payload = callable_offset + record_size;
    let total = base_alignment + payload;
    let (buffer, memory, address) = create_address_buffer(
        instance,
        physical,
        device,
        total,
        vk::BufferUsageFlags::SHADER_BINDING_TABLE_KHR,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let base_offset = align_up(address, base_alignment) - address;
    let aligned_base = address + base_offset;
    let pointer = unsafe { device.map_memory(memory, 0, total, vk::MemoryMapFlags::empty()) }
        .map_err(|error| format!("map SBT memory: {error}"))?;
    let group = |index: usize| -> Result<&[u8], String> {
        handles
            .get(index * handle_size..(index + 1) * handle_size)
            .ok_or_else(|| format!("SBT handles fit {} groups", handles.len() / handle_size))
    };
    unsafe {
        std::ptr::write_bytes(pointer.cast::<u8>(), 0, total as usize);
        let place = |offset: u64, bytes: &[u8]| {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                pointer.cast::<u8>().add((base_offset + offset) as usize),
                bytes.len(),
            );
        };
        place(raygen_offset, group(groups.raygen)?);
        for (index, group_index) in groups.miss.iter().enumerate() {
            place(
                miss_offset + record_size * index as u64,
                group(*group_index)?,
            );
        }
        for (index, group_index) in groups.hit.iter().enumerate() {
            place(
                hit_offset + record_size * index as u64,
                group(*group_index)?,
            );
        }
        place(callable_offset, group(groups.callable)?);
        device.unmap_memory(memory);
    }
    Ok((
        buffer,
        memory,
        [
            vk::StridedDeviceAddressRegionKHR {
                device_address: aligned_base + raygen_offset,
                stride: record_size,
                size: record_size,
            },
            vk::StridedDeviceAddressRegionKHR {
                device_address: aligned_base + miss_offset,
                stride: record_size,
                size: record_size * groups.miss.len() as u64,
            },
            vk::StridedDeviceAddressRegionKHR {
                device_address: aligned_base + hit_offset,
                stride: record_size,
                size: record_size * groups.hit.len() as u64,
            },
            vk::StridedDeviceAddressRegionKHR {
                device_address: aligned_base + callable_offset,
                stride: record_size,
                size: record_size,
            },
        ],
    ))
}

type FnCreateRayTracingPipelines = for<'a> unsafe extern "system" fn(
    vk::Device,
    vk::DeferredOperationKHR,
    vk::PipelineCache,
    u32,
    *const vk::RayTracingPipelineCreateInfoKHR<'a>,
    *const vk::AllocationCallbacks<'_>,
    *mut vk::Pipeline,
) -> vk::Result;
type FnCreateDeferred = unsafe extern "system" fn(
    vk::Device,
    *const vk::AllocationCallbacks<'_>,
    *mut vk::DeferredOperationKHR,
) -> vk::Result;
type FnDestroyDeferred = unsafe extern "system" fn(
    vk::Device,
    vk::DeferredOperationKHR,
    *const vk::AllocationCallbacks<'_>,
);
type FnGetResult = unsafe extern "system" fn(vk::Device, vk::DeferredOperationKHR) -> vk::Result;
type FnJoin = unsafe extern "system" fn(vk::Device, vk::DeferredOperationKHR) -> vk::Result;

fn load_fn<T: Copy>(
    instance: &ash::Instance,
    device: vk::Device,
    name: &CStr,
) -> Result<T, String> {
    let raw = unsafe { instance.get_device_proc_addr(device, name.as_ptr()) }
        .ok_or_else(|| format!("{} unavailable", name.to_string_lossy()))?;
    let raw = unsafe { std::mem::transmute_copy::<unsafe extern "system" fn(), usize>(&raw) };
    Ok(unsafe { std::mem::transmute_copy::<usize, T>(&raw) })
}

unsafe fn create_ray_tracing_pipelines(
    instance: &ash::Instance,
    device: &ash::Device,
    infos: &[vk::RayTracingPipelineCreateInfoKHR<'_>],
) -> Result<Vec<vk::Pipeline>, String> {
    let create: FnCreateRayTracingPipelines =
        load_fn(instance, device.handle(), c"vkCreateRayTracingPipelinesKHR")?;
    let deferred = std::env::var_os("LAMPAS_PROBE_DEFERRED").is_some()
        && !FIRST_DEFERRED.swap(true, Ordering::SeqCst);
    let mut operation = vk::DeferredOperationKHR::null();
    if deferred {
        let create_deferred: FnCreateDeferred =
            load_fn(instance, device.handle(), c"vkCreateDeferredOperationKHR")?;
        let result = unsafe { create_deferred(device.handle(), std::ptr::null(), &mut operation) };
        if result != vk::Result::SUCCESS || operation.is_null() {
            return Err(format!("vkCreateDeferredOperationKHR: {result}"));
        }
    }
    let mut output = vec![vk::Pipeline::null(); infos.len()];
    let result = unsafe {
        create(
            device.handle(),
            operation,
            vk::PipelineCache::null(),
            infos.len() as u32,
            infos.as_ptr(),
            std::ptr::null(),
            output.as_mut_ptr(),
        )
    };
    if deferred {
        let destroy: FnDestroyDeferred =
            load_fn(instance, device.handle(), c"vkDestroyDeferredOperationKHR")?;
        let get_result: FnGetResult = load_fn(
            instance,
            device.handle(),
            c"vkGetDeferredOperationResultKHR",
        )?;
        let join: FnJoin = load_fn(instance, device.handle(), c"vkDeferredOperationJoinKHR")?;
        match result {
            vk::Result::OPERATION_DEFERRED_KHR => {
                println!("probe pipeline deferred");
                loop {
                    let joined = unsafe { join(device.handle(), operation) };
                    if joined == vk::Result::SUCCESS {
                        break;
                    }
                    if joined == vk::Result::THREAD_DONE_KHR {
                        loop {
                            let pending = unsafe { get_result(device.handle(), operation) };
                            if pending != vk::Result::NOT_READY {
                                break;
                            }
                            std::thread::yield_now();
                        }
                        break;
                    }
                    if joined == vk::Result::THREAD_IDLE_KHR {
                        std::thread::yield_now();
                        continue;
                    }
                    return Err(format!("vkDeferredOperationJoinKHR: {joined}"));
                }
                let operation_result = unsafe { get_result(device.handle(), operation) };
                unsafe { destroy(device.handle(), operation, std::ptr::null()) };
                if operation_result != vk::Result::SUCCESS {
                    return Err(format!("deferred ray tracing pipeline: {operation_result}"));
                }
            }
            vk::Result::SUCCESS | vk::Result::OPERATION_NOT_DEFERRED_KHR => {
                let _ = unsafe { get_result(device.handle(), operation) };
                unsafe { destroy(device.handle(), operation, std::ptr::null()) };
            }
            error => {
                unsafe { destroy(device.handle(), operation, std::ptr::null()) };
                return Err(format!("vkCreateRayTracingPipelinesKHR: {error}"));
            }
        }
    } else if result != vk::Result::SUCCESS {
        return Err(format!("vkCreateRayTracingPipelinesKHR: {result}"));
    }
    if output.iter().any(|pipeline| pipeline.is_null()) {
        return Err("vkCreateRayTracingPipelinesKHR returned a null pipeline".to_owned());
    }
    Ok(output)
}

fn run() -> Result<(), String> {
    let directory = PathBuf::from(
        std::env::var_os("LAMPAS_PROBE_SHADER_DIR")
            .ok_or_else(|| "LAMPAS_PROBE_SHADER_DIR is not set".to_owned())?,
    );
    let codes = [
        ("raygen", vk::ShaderStageFlags::RAYGEN_KHR),
        ("miss_a", vk::ShaderStageFlags::MISS_KHR),
        ("miss_b", vk::ShaderStageFlags::MISS_KHR),
        ("ahit", vk::ShaderStageFlags::ANY_HIT_KHR),
        ("chit", vk::ShaderStageFlags::CLOSEST_HIT_KHR),
        ("call", vk::ShaderStageFlags::CALLABLE_KHR),
        ("linked_raygen", vk::ShaderStageFlags::RAYGEN_KHR),
        ("isect", vk::ShaderStageFlags::INTERSECTION_KHR),
        ("pchit", vk::ShaderStageFlags::CLOSEST_HIT_KHR),
    ]
    .into_iter()
    .map(|(name, stage)| Ok((read_spirv(&directory, name)?, stage)))
    .collect::<Result<Vec<_>, String>>()?;
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-ray-tracing-probe")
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
    let mut acceleration =
        vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default().acceleration_structure(true);
    let mut ray_tracing =
        vk::PhysicalDeviceRayTracingPipelineFeaturesKHR::default().ray_tracing_pipeline(true);
    let mut vulkan12 = vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true);
    let features = vk::PhysicalDeviceFeatures::default().shader_int64(true);
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        ash::khr::acceleration_structure::NAME.as_ptr(),
        ash::khr::ray_tracing_pipeline::NAME.as_ptr(),
        ash::khr::deferred_host_operations::NAME.as_ptr(),
        vk::KHR_PIPELINE_LIBRARY_NAME.as_ptr(),
    ];
    let device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions)
        .enabled_features(&features)
        .push_next(&mut acceleration)
        .push_next(&mut ray_tracing)
        .push_next(&mut vulkan12);
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let ray_tracing_device = ash::khr::ray_tracing_pipeline::Device::new(&instance, &device);
    let acceleration_device = ash::khr::acceleration_structure::Device::new(&instance, &device);

    let shader_modules = codes
        .iter()
        .map(|(words, _)| {
            let create = vk::ShaderModuleCreateInfo::default().code(words);
            unsafe { device.create_shader_module(&create, None) }
                .map_err(|error| format!("shader module: {error}"))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let binding = [vk::DescriptorSetLayoutBinding::default()
        .binding(0)
        .descriptor_type(vk::DescriptorType::ACCELERATION_STRUCTURE_KHR)
        .descriptor_count(1)
        .stage_flags(vk::ShaderStageFlags::RAYGEN_KHR)];
    let set_layout = unsafe {
        device.create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default().bindings(&binding),
            None,
        )
    }
    .map_err(|error| format!("descriptor set layout: {error}"))?;
    let layout = unsafe {
        device.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo::default().set_layouts(&[set_layout]),
            None,
        )
    }
    .map_err(|error| format!("pipeline layout: {error}"))?;
    let pool_sizes = [vk::DescriptorPoolSize::default()
        .ty(vk::DescriptorType::ACCELERATION_STRUCTURE_KHR)
        .descriptor_count(1)];
    let descriptor_pool = unsafe {
        device.create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo::default()
                .max_sets(1)
                .pool_sizes(&pool_sizes),
            None,
        )
    }
    .map_err(|error| format!("descriptor pool: {error}"))?;
    let descriptor_set = unsafe {
        device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(descriptor_pool)
                .set_layouts(&[set_layout]),
        )
    }
    .map_err(|error| format!("descriptor set: {error}"))?
    .into_iter()
    .next()
    .ok_or_else(|| "descriptor set allocation returned no set".to_owned())?;

    let resources = create_acceleration_resources(
        &instance,
        found.physical,
        &device,
        &acceleration_device,
        &found,
    )?;
    let mut acceleration_write = vk::WriteDescriptorSetAccelerationStructureKHR::default()
        .acceleration_structures(std::slice::from_ref(&resources.tlas));
    let descriptor_write = vk::WriteDescriptorSet::default()
        .dst_set(descriptor_set)
        .dst_binding(0)
        .descriptor_count(1)
        .descriptor_type(vk::DescriptorType::ACCELERATION_STRUCTURE_KHR)
        .push_next(&mut acceleration_write);
    unsafe { device.update_descriptor_sets(&[descriptor_write], &[]) };

    let stage = |index: usize| {
        let (module, (_, stage)) = (&shader_modules[index], &codes[index]);
        vk::PipelineShaderStageCreateInfo::default()
            .stage(*stage)
            .module(*module)
            .name(c"main")
    };
    let stages: Vec<vk::PipelineShaderStageCreateInfo> = (0..6).map(stage).collect();
    let unused = vk::SHADER_UNUSED_KHR;
    let general = |shader: u32| {
        vk::RayTracingShaderGroupCreateInfoKHR::default()
            .ty(vk::RayTracingShaderGroupTypeKHR::GENERAL)
            .general_shader(shader)
            .closest_hit_shader(unused)
            .any_hit_shader(unused)
            .intersection_shader(unused)
    };
    let hit = |closest_hit: u32, any_hit: u32| {
        vk::RayTracingShaderGroupCreateInfoKHR::default()
            .ty(vk::RayTracingShaderGroupTypeKHR::TRIANGLES_HIT_GROUP)
            .general_shader(unused)
            .closest_hit_shader(closest_hit)
            .any_hit_shader(any_hit)
            .intersection_shader(unused)
    };
    let procedural = |closest_hit: u32, any_hit: u32, intersection: u32| {
        vk::RayTracingShaderGroupCreateInfoKHR::default()
            .ty(vk::RayTracingShaderGroupTypeKHR::PROCEDURAL_HIT_GROUP)
            .general_shader(unused)
            .closest_hit_shader(closest_hit)
            .any_hit_shader(any_hit)
            .intersection_shader(intersection)
    };
    let groups = [
        general(0),
        general(1),
        general(2),
        hit(4, 3),
        general(5),
        hit(4, unused),
    ];
    let pipeline_info = vk::RayTracingPipelineCreateInfoKHR::default()
        .stages(&stages)
        .groups(&groups)
        .max_pipeline_ray_recursion_depth(2)
        .layout(layout)
        .base_pipeline_index(-1);
    let pipeline = unsafe { create_ray_tracing_pipelines(&instance, &device, &[pipeline_info]) }?
        .into_iter()
        .next()
        .ok_or_else(|| "ray tracing pipeline creation returned no pipeline".to_owned())?;
    let handle_size = found.properties.shader_group_handle_size as usize;
    let handles = unsafe {
        ray_tracing_device.get_ray_tracing_shader_group_handles(
            pipeline,
            0,
            groups.len() as u32,
            handle_size * groups.len(),
        )
    }
    .map_err(|error| format!("shader group handles: {error}"))?;
    let (sbt_buffer, sbt_memory, regions) = create_sbt(
        &instance,
        found.physical,
        &device,
        &handles,
        handle_size,
        &found.properties,
        SbtGroups {
            raygen: 0,
            miss: &[1, 2],
            hit: &[3, 5],
            callable: 4,
        },
    )?;
    let interface = vk::RayTracingPipelineInterfaceCreateInfoKHR::default()
        .max_pipeline_ray_payload_size(4)
        .max_pipeline_ray_hit_attribute_size(8);
    let library_groups = [general(0), general(1), general(2), general(3)];
    let library_stage_modules = [6usize, 1, 2, 5];
    let library_stages: Vec<vk::PipelineShaderStageCreateInfo> =
        library_stage_modules.into_iter().map(stage).collect();
    let library_info = vk::RayTracingPipelineCreateInfoKHR::default()
        .flags(vk::PipelineCreateFlags::LIBRARY_KHR)
        .stages(&library_stages)
        .groups(&library_groups)
        .max_pipeline_ray_recursion_depth(2)
        .layout(layout)
        .library_interface(&interface)
        .base_pipeline_index(-1);
    let hit_groups = [
        hit(1, 0),
        hit(1, unused),
        procedural(3, unused, 2),
        procedural(3, 0, 2),
    ];
    let hit_stage_modules = [3usize, 4, 7, 8];
    let hit_stages: Vec<vk::PipelineShaderStageCreateInfo> =
        hit_stage_modules.into_iter().map(stage).collect();
    let hit_library_info = vk::RayTracingPipelineCreateInfoKHR::default()
        .flags(vk::PipelineCreateFlags::LIBRARY_KHR)
        .stages(&hit_stages)
        .groups(&hit_groups)
        .max_pipeline_ray_recursion_depth(2)
        .layout(layout)
        .library_interface(&interface)
        .base_pipeline_index(-1);
    let libraries = unsafe {
        create_ray_tracing_pipelines(&instance, &device, &[library_info, hit_library_info])
    }
    .map_err(|error| format!("ray tracing pipeline libraries: {error}"))?;
    if libraries.len() != 2 {
        return Err("ray tracing pipeline library creation returned fewer pipelines".to_owned());
    }
    let library_handles = [libraries[0], libraries[1]];
    let linked_library_info =
        vk::PipelineLibraryCreateInfoKHR::default().libraries(&library_handles);
    let linked_info = vk::RayTracingPipelineCreateInfoKHR::default()
        .max_pipeline_ray_recursion_depth(2)
        .layout(layout)
        .library_info(&linked_library_info)
        .library_interface(&interface)
        .base_pipeline_index(-1);
    let linked_pipeline =
        unsafe { create_ray_tracing_pipelines(&instance, &device, &[linked_info]) }
            .map_err(|error| format!("linked ray tracing pipeline: {error}"))?
            .into_iter()
            .next()
            .ok_or_else(|| {
                "linked ray tracing pipeline creation returned no pipeline".to_owned()
            })?;
    let linked_group_count = 8usize;
    let linked_handles = unsafe {
        ray_tracing_device.get_ray_tracing_shader_group_handles(
            linked_pipeline,
            0,
            linked_group_count as u32,
            handle_size * linked_group_count,
        )
    }
    .map_err(|error| format!("linked shader group handles: {error}"))?;
    let (linked_sbt_buffer, linked_sbt_memory, linked_regions) = create_sbt(
        &instance,
        found.physical,
        &device,
        &linked_handles,
        handle_size,
        &found.properties,
        SbtGroups {
            raygen: 0,
            miss: &[1, 2],
            hit: &[4, 5, 6, 7],
            callable: 3,
        },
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
            record_acceleration_builds(&device, &acceleration_device, command, &resources);
            device.cmd_bind_pipeline(command, vk::PipelineBindPoint::RAY_TRACING_KHR, pipeline);
            device.cmd_bind_descriptor_sets(
                command,
                vk::PipelineBindPoint::RAY_TRACING_KHR,
                layout,
                0,
                &[descriptor_set],
                &[],
            );
            ray_tracing_device.cmd_trace_rays(
                command,
                &regions[0],
                &regions[1],
                &regions[2],
                &regions[3],
                1,
                1,
                1,
            );
            device.cmd_bind_pipeline(
                command,
                vk::PipelineBindPoint::RAY_TRACING_KHR,
                linked_pipeline,
            );
            device.cmd_bind_descriptor_sets(
                command,
                vk::PipelineBindPoint::RAY_TRACING_KHR,
                layout,
                0,
                &[descriptor_set],
                &[],
            );
            ray_tracing_device.cmd_trace_rays(
                command,
                &linked_regions[0],
                &linked_regions[1],
                &linked_regions[2],
                &linked_regions[3],
                1,
                1,
                1,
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
        acceleration_device.destroy_acceleration_structure(resources.tlas, None);
        acceleration_device.destroy_acceleration_structure(resources.aabb_blas, None);
        acceleration_device.destroy_acceleration_structure(resources.blas, None);
        device.destroy_buffer(resources.tlas_buffer, None);
        device.free_memory(resources.tlas_memory, None);
        device.destroy_buffer(resources.aabb_blas_buffer, None);
        device.free_memory(resources.aabb_blas_memory, None);
        device.destroy_buffer(resources.blas_buffer, None);
        device.free_memory(resources.blas_memory, None);
        device.destroy_buffer(resources.vertex_buffer, None);
        device.free_memory(resources.vertex_memory, None);
        device.destroy_buffer(resources.box_buffer, None);
        device.free_memory(resources.box_memory, None);
        device.destroy_buffer(resources.instance_buffer, None);
        device.free_memory(resources.instance_memory, None);
        device.destroy_buffer(resources.scratch_buffer, None);
        device.free_memory(resources.scratch_memory, None);
        device.destroy_descriptor_pool(descriptor_pool, None);
        device.destroy_descriptor_set_layout(set_layout, None);
        device.destroy_semaphore(acquire, None);
        device.destroy_semaphore(rendered, None);
        device.destroy_command_pool(pool, None);
        for view in views {
            device.destroy_image_view(view, None);
        }
        swapchain_device.destroy_swapchain(swapchain, None);
        device.destroy_buffer(linked_sbt_buffer, None);
        device.free_memory(linked_sbt_memory, None);
        device.destroy_pipeline(linked_pipeline, None);
        device.destroy_pipeline(library_handles[0], None);
        device.destroy_pipeline(library_handles[1], None);
        device.destroy_buffer(sbt_buffer, None);
        device.free_memory(sbt_memory, None);
        device.destroy_pipeline(pipeline, None);
        device.destroy_pipeline_layout(layout, None);
        for module in shader_modules {
            device.destroy_shader_module(module, None);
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
