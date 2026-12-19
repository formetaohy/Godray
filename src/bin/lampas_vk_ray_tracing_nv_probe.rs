#![cfg(target_os = "windows")]

use std::mem::size_of;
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

const RAY_TRACING_USAGE: vk::BufferUsageFlags = vk::BufferUsageFlags::from_raw(0x400);
const ACCELERATION_STRUCTURE_COMPACTED_SIZE: vk::QueryType = vk::QueryType::from_raw(1_000_165_000);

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
            let class_name = wide("lampas-vk-ray-tracing-nv-probe");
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
            let title = wide("lampas vk ray tracing nv probe");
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
    handle_size: usize,
    base_alignment: u64,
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
            || !has_extension(instance, physical, c"VK_NV_ray_tracing")?
        {
            continue;
        }
        let mut features = vk::PhysicalDeviceFeatures2::default();
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        if features.features.shader_int64 != vk::TRUE {
            continue;
        }
        let mut ray_properties = vk::PhysicalDeviceRayTracingPropertiesNV::default();
        let mut properties2 =
            vk::PhysicalDeviceProperties2::default().push_next(&mut ray_properties);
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
                    handle_size: ray_properties.shader_group_handle_size.max(1) as usize,
                    base_alignment: u64::from(ray_properties.shader_group_base_alignment.max(1)),
                });
            }
        }
    }
    Err(
        "ray tracing unsupported: no physical device supports VK_NV_ray_tracing with shaderInt64 and present"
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

fn create_buffer(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    size: u64,
    usage: vk::BufferUsageFlags,
    flags: vk::MemoryPropertyFlags,
) -> Result<(vk::Buffer, vk::DeviceMemory), String> {
    let info = vk::BufferCreateInfo::default()
        .size(size.max(1))
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = unsafe { device.create_buffer(&info, None) }
        .map_err(|error| format!("create buffer: {error}"))?;
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let memory_type = find_memory_type(instance, physical, &requirements, flags)?;
    let allocation = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size.max(1))
        .memory_type_index(memory_type);
    let memory = unsafe { device.allocate_memory(&allocation, None) }
        .map_err(|error| format!("allocate buffer memory: {error}"))?;
    unsafe { device.bind_buffer_memory(buffer, memory, 0) }
        .map_err(|error| format!("bind buffer memory: {error}"))?;
    Ok((buffer, memory))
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

struct BoundAcceleration {
    handle: vk::AccelerationStructureNV,
    memory: vk::DeviceMemory,
}

struct AccelerationResources {
    blas: BoundAcceleration,
    aabb_blas: BoundAcceleration,
    tlas: BoundAcceleration,
    vertex_buffer: vk::Buffer,
    vertex_memory: vk::DeviceMemory,
    box_buffer: vk::Buffer,
    box_memory: vk::DeviceMemory,
    instance_buffer: vk::Buffer,
    instance_memory: vk::DeviceMemory,
    scratch_buffer: vk::Buffer,
    scratch_memory: vk::DeviceMemory,
}

fn create_acceleration(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    nv: &ash::nv::ray_tracing::Device,
    info: &vk::AccelerationStructureInfoNV<'_>,
    label: &str,
) -> Result<BoundAcceleration, String> {
    let create = vk::AccelerationStructureCreateInfoNV::default().info(*info);
    let handle = unsafe { nv.create_acceleration_structure(&create, None) }
        .map_err(|error| format!("create {label} acceleration structure: {error}"))?;
    let requirements_info = vk::AccelerationStructureMemoryRequirementsInfoNV::default()
        .ty(vk::AccelerationStructureMemoryRequirementsTypeNV::OBJECT)
        .acceleration_structure(handle);
    let requirements =
        unsafe { nv.get_acceleration_structure_memory_requirements(&requirements_info) }
            .memory_requirements;
    let memory_type = match find_memory_type(
        instance,
        physical,
        &requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    ) {
        Ok(memory_type) => memory_type,
        Err(error) => {
            unsafe { nv.destroy_acceleration_structure(handle, None) };
            return Err(error);
        }
    };
    let allocation = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size.max(1))
        .memory_type_index(memory_type);
    let memory = match unsafe { device.allocate_memory(&allocation, None) } {
        Ok(memory) => memory,
        Err(error) => {
            unsafe { nv.destroy_acceleration_structure(handle, None) };
            return Err(format!(
                "allocate {label} acceleration structure memory: {error}"
            ));
        }
    };
    let bind = [vk::BindAccelerationStructureMemoryInfoNV::default()
        .acceleration_structure(handle)
        .memory(memory)
        .memory_offset(0)];
    if let Err(error) = unsafe { nv.bind_acceleration_structure_memory(&bind) } {
        unsafe {
            nv.destroy_acceleration_structure(handle, None);
            device.free_memory(memory, None);
        }
        return Err(format!(
            "bind {label} acceleration structure memory: {error}"
        ));
    }
    Ok(BoundAcceleration { handle, memory })
}

fn scratch_requirements(
    nv: &ash::nv::ray_tracing::Device,
    structure: vk::AccelerationStructureNV,
) -> vk::MemoryRequirements {
    let info = vk::AccelerationStructureMemoryRequirementsInfoNV::default()
        .ty(vk::AccelerationStructureMemoryRequirementsTypeNV::BUILD_SCRATCH)
        .acceleration_structure(structure);
    unsafe { nv.get_acceleration_structure_memory_requirements(&info) }.memory_requirements
}

fn create_acceleration_resources(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    nv: &ash::nv::ray_tracing::Device,
) -> Result<AccelerationResources, String> {
    let vertices: [[f32; 3]; 3] = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]];
    let vertex_bytes: Vec<u8> = vertices
        .iter()
        .flat_map(|vertex| vertex.iter().flat_map(|value| value.to_le_bytes()))
        .collect();
    let (vertex_buffer, vertex_memory) = create_buffer(
        instance,
        physical,
        device,
        vertex_bytes.len() as u64,
        RAY_TRACING_USAGE,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    write_mapped(device, vertex_memory, 0, &vertex_bytes)?;

    let triangles = vk::GeometryTrianglesNV::default()
        .vertex_data(vertex_buffer)
        .vertex_offset(0)
        .vertex_count(3)
        .vertex_stride(12)
        .vertex_format(vk::Format::R32G32B32_SFLOAT)
        .index_type(vk::IndexType::NONE_NV);
    let blas_geometry = [vk::GeometryNV::default()
        .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
        .flags(vk::GeometryFlagsKHR::empty())
        .geometry(vk::GeometryDataNV::default().triangles(triangles))];
    let blas_info = vk::AccelerationStructureInfoNV::default()
        .ty(vk::AccelerationStructureTypeNV::BOTTOM_LEVEL)
        .flags(
            vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE
                | vk::BuildAccelerationStructureFlagsKHR::ALLOW_COMPACTION,
        )
        .geometries(&blas_geometry);
    let blas = create_acceleration(instance, physical, device, nv, &blas_info, "triangle BLAS")?;

    let bounds: [f32; 6] = [-0.25, -0.25, -0.25, 0.25, 0.25, 0.25];
    let box_bytes: Vec<u8> = bounds
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let (box_buffer, box_memory) = create_buffer(
        instance,
        physical,
        device,
        box_bytes.len() as u64,
        RAY_TRACING_USAGE,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    write_mapped(device, box_memory, 0, &box_bytes)?;
    let aabbs = vk::GeometryAABBNV::default()
        .aabb_data(box_buffer)
        .num_aab_bs(1)
        .stride(size_of::<[f32; 6]>() as u32)
        .offset(0);
    let aabb_geometry = [vk::GeometryNV::default()
        .geometry_type(vk::GeometryTypeKHR::AABBS)
        .flags(vk::GeometryFlagsKHR::empty())
        .geometry(vk::GeometryDataNV::default().aabbs(aabbs))];
    let aabb_info = vk::AccelerationStructureInfoNV::default()
        .ty(vk::AccelerationStructureTypeNV::BOTTOM_LEVEL)
        .flags(
            vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE
                | vk::BuildAccelerationStructureFlagsKHR::ALLOW_COMPACTION,
        )
        .geometries(&aabb_geometry);
    let aabb_blas = create_acceleration(instance, physical, device, nv, &aabb_info, "AABB BLAS")?;

    let blas_reference = unsafe { nv.get_acceleration_structure_handle(blas.handle) }
        .map_err(|error| format!("triangle BLAS handle: {error}"))?;
    let aabb_reference = unsafe { nv.get_acceleration_structure_handle(aabb_blas.handle) }
        .map_err(|error| format!("AABB BLAS handle: {error}"))?;
    let transform = |x: f32, y: f32| vk::TransformMatrixKHR {
        matrix: [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, y, 0.0, 0.0, 1.0, 0.0],
    };
    let make_instance =
        |transform, id, offset, reference: u64| vk::AccelerationStructureInstanceKHR {
            transform,
            instance_custom_index_and_mask: vk::Packed24_8::new(id, 0xff),
            instance_shader_binding_table_record_offset_and_flags: vk::Packed24_8::new(offset, 0),
            acceleration_structure_reference: vk::AccelerationStructureReferenceKHR {
                device_handle: reference,
            },
        };
    let instances_data = [
        make_instance(transform(-1.5, 0.0), 0, 0, blas_reference),
        make_instance(transform(1.5, 0.0), 1, 1, blas_reference),
        make_instance(transform(0.0, 4.0), 2, 2, aabb_reference),
        make_instance(transform(3.0, 4.0), 3, 3, aabb_reference),
    ];
    let instance_bytes = unsafe {
        std::slice::from_raw_parts(
            instances_data.as_ptr().cast::<u8>(),
            size_of::<vk::AccelerationStructureInstanceKHR>() * instances_data.len(),
        )
    };
    let (instance_buffer, instance_memory) = create_buffer(
        instance,
        physical,
        device,
        instance_bytes.len() as u64,
        RAY_TRACING_USAGE,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    write_mapped(device, instance_memory, 0, instance_bytes)?;

    let tlas_info = vk::AccelerationStructureInfoNV::default()
        .ty(vk::AccelerationStructureTypeNV::TOP_LEVEL)
        .flags(
            vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE
                | vk::BuildAccelerationStructureFlagsKHR::ALLOW_COMPACTION,
        )
        .instance_count(instances_data.len() as u32);
    let tlas = create_acceleration(instance, physical, device, nv, &tlas_info, "TLAS")?;

    let scratch_size = [
        scratch_requirements(nv, blas.handle),
        scratch_requirements(nv, aabb_blas.handle),
        scratch_requirements(nv, tlas.handle),
    ]
    .iter()
    .map(|requirements| requirements.size)
    .max()
    .unwrap_or(1);
    let (scratch_buffer, scratch_memory) = create_buffer(
        instance,
        physical,
        device,
        scratch_size,
        RAY_TRACING_USAGE,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    Ok(AccelerationResources {
        blas,
        aabb_blas,
        tlas,
        vertex_buffer,
        vertex_memory,
        box_buffer,
        box_memory,
        instance_buffer,
        instance_memory,
        scratch_buffer,
        scratch_memory,
    })
}

fn record_acceleration_builds(
    device: &ash::Device,
    nv: &ash::nv::ray_tracing::Device,
    command: vk::CommandBuffer,
    resources: &AccelerationResources,
    query_pool: vk::QueryPool,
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
    let flags = vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE
        | vk::BuildAccelerationStructureFlagsKHR::ALLOW_COMPACTION;
    let triangles = vk::GeometryTrianglesNV::default()
        .vertex_data(resources.vertex_buffer)
        .vertex_offset(0)
        .vertex_count(3)
        .vertex_stride(12)
        .vertex_format(vk::Format::R32G32B32_SFLOAT)
        .index_type(vk::IndexType::NONE_NV);
    let blas_geometry = [vk::GeometryNV::default()
        .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
        .flags(vk::GeometryFlagsKHR::empty())
        .geometry(vk::GeometryDataNV::default().triangles(triangles))];
    let blas_info = vk::AccelerationStructureInfoNV::default()
        .ty(vk::AccelerationStructureTypeNV::BOTTOM_LEVEL)
        .flags(flags)
        .geometries(&blas_geometry);
    unsafe {
        nv.cmd_build_acceleration_structure(
            command,
            &blas_info,
            vk::Buffer::null(),
            0,
            false,
            resources.blas.handle,
            vk::AccelerationStructureNV::null(),
            resources.scratch_buffer,
            0,
        );
    }
    barrier(
        vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR,
        vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR,
        vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR,
    );
    let aabbs = vk::GeometryAABBNV::default()
        .aabb_data(resources.box_buffer)
        .num_aab_bs(1)
        .stride(size_of::<[f32; 6]>() as u32)
        .offset(0);
    let aabb_geometry = [vk::GeometryNV::default()
        .geometry_type(vk::GeometryTypeKHR::AABBS)
        .flags(vk::GeometryFlagsKHR::empty())
        .geometry(vk::GeometryDataNV::default().aabbs(aabbs))];
    let aabb_info = vk::AccelerationStructureInfoNV::default()
        .ty(vk::AccelerationStructureTypeNV::BOTTOM_LEVEL)
        .flags(flags)
        .geometries(&aabb_geometry);
    unsafe {
        nv.cmd_build_acceleration_structure(
            command,
            &aabb_info,
            vk::Buffer::null(),
            0,
            false,
            resources.aabb_blas.handle,
            vk::AccelerationStructureNV::null(),
            resources.scratch_buffer,
            0,
        );
    }
    barrier(
        vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR,
        vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR,
        vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR,
    );
    let tlas_info = vk::AccelerationStructureInfoNV::default()
        .ty(vk::AccelerationStructureTypeNV::TOP_LEVEL)
        .flags(flags)
        .instance_count(4);
    unsafe {
        nv.cmd_build_acceleration_structure(
            command,
            &tlas_info,
            resources.instance_buffer,
            0,
            false,
            resources.tlas.handle,
            vk::AccelerationStructureNV::null(),
            resources.scratch_buffer,
            0,
        );
    }
    barrier(
        vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR,
        vk::AccessFlags::ACCELERATION_STRUCTURE_READ_KHR,
        vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR
            | vk::PipelineStageFlags::RAY_TRACING_SHADER_KHR,
    );
    unsafe {
        device.cmd_reset_query_pool(command, query_pool, 0, 3);
        nv.cmd_write_acceleration_structures_properties(
            command,
            &[
                resources.tlas.handle,
                resources.blas.handle,
                resources.aabb_blas.handle,
            ],
            ACCELERATION_STRUCTURE_COMPACTED_SIZE,
            query_pool,
            0,
        );
    }
}

struct SbtLayout {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    raygen_offset: u64,
    miss_offset: u64,
    hit_offset: u64,
    callable_offset: u64,
    stride: u64,
}

fn create_sbt(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    handles: &[u8],
    handle_size: usize,
    base_alignment: u64,
) -> Result<SbtLayout, String> {
    let record_size = align_up(handle_size as u64, 16);
    let raygen_offset = 0u64;
    let miss_offset = align_up(record_size, base_alignment);
    let hit_offset = align_up(miss_offset + record_size * 2, base_alignment);
    let callable_offset = align_up(hit_offset + record_size * 2, base_alignment);
    let total = align_up(callable_offset + record_size, base_alignment);
    let (buffer, memory) = create_buffer(
        instance,
        physical,
        device,
        total,
        RAY_TRACING_USAGE,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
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
                pointer.cast::<u8>().add(offset as usize),
                bytes.len(),
            );
        };
        place(raygen_offset, group(0)?);
        place(miss_offset, group(1)?);
        place(miss_offset + record_size, group(2)?);
        place(hit_offset, group(3)?);
        place(hit_offset + record_size, group(5)?);
        place(callable_offset, group(4)?);
        device.unmap_memory(memory);
    }
    Ok(SbtLayout {
        buffer,
        memory,
        raygen_offset,
        miss_offset,
        hit_offset,
        callable_offset,
        stride: record_size,
    })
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
    ]
    .into_iter()
    .map(|(name, stage)| Ok((read_spirv(&directory, name)?, stage)))
    .collect::<Result<Vec<_>, String>>()?;
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-ray-tracing-nv-probe")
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
    let features = vk::PhysicalDeviceFeatures::default().shader_int64(true);
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        c"VK_NV_ray_tracing".as_ptr(),
    ];
    let device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create)
        .enabled_extension_names(&device_extensions)
        .enabled_features(&features);
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let nv = ash::nv::ray_tracing::Device::new(&instance, &device);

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
        .descriptor_type(vk::DescriptorType::ACCELERATION_STRUCTURE_NV)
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
        .ty(vk::DescriptorType::ACCELERATION_STRUCTURE_NV)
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

    let resources = create_acceleration_resources(&instance, found.physical, &device, &nv)?;
    let mut acceleration_write = vk::WriteDescriptorSetAccelerationStructureNV::default()
        .acceleration_structures(std::slice::from_ref(&resources.tlas.handle));
    let descriptor_write = vk::WriteDescriptorSet::default()
        .dst_set(descriptor_set)
        .dst_binding(0)
        .descriptor_count(1)
        .descriptor_type(vk::DescriptorType::ACCELERATION_STRUCTURE_NV)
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
        vk::RayTracingShaderGroupCreateInfoNV::default()
            .ty(vk::RayTracingShaderGroupTypeKHR::GENERAL)
            .general_shader(shader)
            .closest_hit_shader(unused)
            .any_hit_shader(unused)
            .intersection_shader(unused)
    };
    let hit = |closest_hit: u32, any_hit: u32| {
        vk::RayTracingShaderGroupCreateInfoNV::default()
            .ty(vk::RayTracingShaderGroupTypeKHR::TRIANGLES_HIT_GROUP)
            .general_shader(unused)
            .closest_hit_shader(closest_hit)
            .any_hit_shader(any_hit)
            .intersection_shader(unused)
    };
    let groups = [
        general(0),
        general(1),
        general(2),
        hit(4, 3),
        general(5),
        hit(4, unused),
    ];
    let pipeline_info = vk::RayTracingPipelineCreateInfoNV::default()
        .stages(&stages)
        .groups(&groups)
        .max_recursion_depth(2)
        .layout(layout)
        .base_pipeline_index(-1);
    let pipeline = unsafe {
        nv.create_ray_tracing_pipelines(
            vk::PipelineCache::null(),
            std::slice::from_ref(&pipeline_info),
            None,
        )
    }
    .map_err(|(_, error)| format!("ray tracing pipeline: {error}"))?
    .into_iter()
    .next()
    .ok_or_else(|| "ray tracing pipeline creation returned no pipeline".to_owned())?;
    let mut handles = vec![0u8; found.handle_size * groups.len()];
    unsafe {
        nv.get_ray_tracing_shader_group_handles(pipeline, 0, groups.len() as u32, &mut handles)
    }
    .map_err(|error| format!("shader group handles: {error}"))?;
    let sbt = create_sbt(
        &instance,
        found.physical,
        &device,
        &handles,
        found.handle_size,
        found.base_alignment,
    )?;
    let query_pool = unsafe {
        device.create_query_pool(
            &vk::QueryPoolCreateInfo::default()
                .query_type(ACCELERATION_STRUCTURE_COMPACTED_SIZE)
                .query_count(3),
            None,
        )
    }
    .map_err(|error| format!("query pool: {error}"))?;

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
            record_acceleration_builds(&device, &nv, command, &resources, query_pool);
            device.cmd_bind_pipeline(command, vk::PipelineBindPoint::RAY_TRACING_KHR, pipeline);
            device.cmd_bind_descriptor_sets(
                command,
                vk::PipelineBindPoint::RAY_TRACING_KHR,
                layout,
                0,
                &[descriptor_set],
                &[],
            );
            nv.cmd_trace_rays(
                command,
                sbt.buffer,
                sbt.raygen_offset,
                sbt.buffer,
                sbt.miss_offset,
                sbt.stride,
                sbt.buffer,
                sbt.hit_offset,
                sbt.stride,
                sbt.buffer,
                sbt.callable_offset,
                sbt.stride,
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
        nv.destroy_acceleration_structure(resources.tlas.handle, None);
        nv.destroy_acceleration_structure(resources.aabb_blas.handle, None);
        nv.destroy_acceleration_structure(resources.blas.handle, None);
        device.free_memory(resources.tlas.memory, None);
        device.free_memory(resources.aabb_blas.memory, None);
        device.free_memory(resources.blas.memory, None);
        device.destroy_buffer(resources.vertex_buffer, None);
        device.free_memory(resources.vertex_memory, None);
        device.destroy_buffer(resources.box_buffer, None);
        device.free_memory(resources.box_memory, None);
        device.destroy_buffer(resources.instance_buffer, None);
        device.free_memory(resources.instance_memory, None);
        device.destroy_buffer(resources.scratch_buffer, None);
        device.free_memory(resources.scratch_memory, None);
        device.destroy_query_pool(query_pool, None);
        device.destroy_semaphore(acquire, None);
        device.destroy_semaphore(rendered, None);
        device.destroy_descriptor_pool(descriptor_pool, None);
        device.destroy_descriptor_set_layout(set_layout, None);
        device.destroy_command_pool(pool, None);
        device.destroy_buffer(sbt.buffer, None);
        device.free_memory(sbt.memory, None);
        device.destroy_pipeline(pipeline, None);
        device.destroy_pipeline_layout(layout, None);
        for module in shader_modules {
            device.destroy_shader_module(module, None);
        }
        for view in views {
            device.destroy_image_view(view, None);
        }
        device.destroy_render_pass(render_pass, None);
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
