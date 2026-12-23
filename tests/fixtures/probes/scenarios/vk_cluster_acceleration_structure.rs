use std::ffi::c_void;

use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, align_up, create_device, create_standard_swapchain, find_memory_type,
    has_extension, win32_context, write_mapped,
};
use ash::vk;

const CLUSTER_EXTENSION: &std::ffi::CStr = c"VK_NV_cluster_acceleration_structure";
const STRUCTURE_TYPE_PHYSICAL_DEVICE_CLUSTER_ACCELERATION_STRUCTURE_FEATURES_NV: i32 =
    1_000_569_000;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_CLUSTER_ACCELERATION_STRUCTURE_PROPERTIES_NV: i32 =
    1_000_569_001;
const STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_TRIANGLE_CLUSTER_INPUT_NV: i32 = 1_000_569_003;
const STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_INPUT_INFO_NV: i32 = 1_000_569_005;
const STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_COMMANDS_INFO_NV: i32 = 1_000_569_006;
const ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY: vk::BufferUsageFlags =
    vk::BufferUsageFlags::from_raw(1 << 19);
const ACCELERATION_STRUCTURE_STORAGE: vk::BufferUsageFlags =
    vk::BufferUsageFlags::from_raw(1 << 20);
const PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD: vk::PipelineStageFlags2 =
    vk::PipelineStageFlags2::from_raw(1 << 25);
const ACCESS_ACCELERATION_STRUCTURE_READ: vk::AccessFlags2 = vk::AccessFlags2::from_raw(1 << 21);
const ACCESS_ACCELERATION_STRUCTURE_WRITE: vk::AccessFlags2 = vk::AccessFlags2::from_raw(1 << 22);
const OP_TYPE_BUILD_TRIANGLE_CLUSTER: i32 = 2;
const OP_MODE_IMPLICIT_DESTINATIONS: i32 = 0;

#[repr(C)]
struct ClusterFeaturesNv {
    s_type: i32,
    p_next: *mut c_void,
    cluster_acceleration_structure: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ClusterPropertiesNv {
    s_type: i32,
    p_next: *mut c_void,
    max_vertices_per_cluster: u32,
    max_triangles_per_cluster: u32,
    cluster_scratch_byte_alignment: u32,
    cluster_byte_alignment: u32,
    cluster_template_byte_alignment: u32,
    cluster_bottom_level_byte_alignment: u32,
    cluster_template_bounds_byte_alignment: u32,
    max_cluster_geometry_index: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ClusterTriangleInputNv {
    s_type: i32,
    p_next: *const c_void,
    vertex_format: i32,
    max_geometry_index_value: u32,
    max_cluster_unique_geometry_count: u32,
    max_cluster_triangle_count: u32,
    max_cluster_vertex_count: u32,
    max_total_triangle_count: u32,
    max_total_vertex_count: u32,
    min_position_truncate_bit_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ClusterInputInfoNv {
    s_type: i32,
    p_next: *const c_void,
    max_acceleration_structure_count: u32,
    flags: u32,
    op_type: i32,
    op_mode: i32,
    op_input: *const ClusterTriangleInputNv,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct StridedDeviceAddressRegion {
    device_address: vk::DeviceAddress,
    stride: vk::DeviceSize,
    size: vk::DeviceSize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ClusterCommandsInfoNv {
    s_type: i32,
    p_next: *const c_void,
    input: ClusterInputInfoNv,
    dst_implicit_data: vk::DeviceAddress,
    scratch_data: vk::DeviceAddress,
    dst_addresses_array: StridedDeviceAddressRegion,
    dst_sizes_array: StridedDeviceAddressRegion,
    src_infos_array: StridedDeviceAddressRegion,
    src_infos_count: vk::DeviceAddress,
    address_resolution_flags: u32,
}

type FnGetClusterBuildSizes = unsafe extern "system" fn(
    vk::Device,
    *const ClusterInputInfoNv,
    *mut vk::AccelerationStructureBuildSizesInfoKHR,
);
type FnCmdBuildClusterIndirect =
    unsafe extern "system" fn(vk::CommandBuffer, *const ClusterCommandsInfoNv);

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
    properties: ClusterPropertiesNv,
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
            || !has_extension(instance, physical, CLUSTER_EXTENSION)?
        {
            continue;
        }
        let mut cluster = ClusterFeaturesNv {
            s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_CLUSTER_ACCELERATION_STRUCTURE_FEATURES_NV,
            p_next: std::ptr::null_mut(),
            cluster_acceleration_structure: 0,
        };
        let mut acceleration = vk::PhysicalDeviceAccelerationStructureFeaturesKHR {
            p_next: (&mut cluster as *mut ClusterFeaturesNv).cast(),
            ..Default::default()
        };
        let mut vulkan12 = vk::PhysicalDeviceVulkan12Features {
            p_next: (&mut acceleration as *mut vk::PhysicalDeviceAccelerationStructureFeaturesKHR)
                .cast(),
            ..Default::default()
        };
        let mut vulkan13 = vk::PhysicalDeviceVulkan13Features {
            p_next: (&mut vulkan12 as *mut vk::PhysicalDeviceVulkan12Features).cast(),
            ..Default::default()
        };
        let mut features = vk::PhysicalDeviceFeatures2 {
            p_next: (&mut vulkan13 as *mut vk::PhysicalDeviceVulkan13Features).cast(),
            ..Default::default()
        };
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        if acceleration.acceleration_structure != vk::TRUE
            || cluster.cluster_acceleration_structure != vk::TRUE
            || vulkan12.buffer_device_address != vk::TRUE
            || vulkan13.synchronization2 != vk::TRUE
        {
            continue;
        }
        let mut properties_raw = ClusterPropertiesNv {
            s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_CLUSTER_ACCELERATION_STRUCTURE_PROPERTIES_NV,
            p_next: std::ptr::null_mut(),
            ..ClusterPropertiesNv::default()
        };
        let mut properties = vk::PhysicalDeviceProperties2 {
            p_next: (&mut properties_raw as *mut ClusterPropertiesNv).cast(),
            ..Default::default()
        };
        unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
        if properties_raw.max_triangles_per_cluster < 1
            || properties_raw.max_vertices_per_cluster < 3
        {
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
                    properties: properties_raw,
                });
            }
        }
    }
    Err(
        "cluster acceleration structure unsupported: no physical device supports VK_NV_cluster_acceleration_structure with VK_KHR_acceleration_structure, buffer device addresses and a present graphics queue"
            .to_owned(),
    )
}

fn create_address_buffer(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    size: u64,
    usage: vk::BufferUsageFlags,
    flags: vk::MemoryPropertyFlags,
) -> Result<(vk::Buffer, vk::DeviceMemory, vk::DeviceAddress), String> {
    let combined = usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
    let info = vk::BufferCreateInfo::default()
        .size(size.max(1))
        .usage(combined)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = unsafe { device.create_buffer(&info, None) }
        .map_err(|error| format!("create cluster buffer: {error}"))?;
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let memory_type = find_memory_type(instance, physical, &requirements, flags)?;
    let mut address_info =
        vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
    let allocation = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size.max(1))
        .memory_type_index(memory_type)
        .push_next(&mut address_info);
    let memory = unsafe { device.allocate_memory(&allocation, None) }
        .map_err(|error| format!("allocate cluster buffer memory: {error}"))?;
    unsafe { device.bind_buffer_memory(buffer, memory, 0) }
        .map_err(|error| format!("bind cluster buffer memory: {error}"))?;
    let info = vk::BufferDeviceAddressInfo::default().buffer(buffer);
    let address = unsafe { device.get_buffer_device_address(&info) };
    Ok((buffer, memory, address))
}

struct Resources {
    vertex_buffer: vk::Buffer,
    vertex_memory: vk::DeviceMemory,
    index_buffer: vk::Buffer,
    index_memory: vk::DeviceMemory,
    info_buffer: vk::Buffer,
    info_memory: vk::DeviceMemory,
    count_buffer: vk::Buffer,
    count_memory: vk::DeviceMemory,
    address_buffer: vk::Buffer,
    address_memory: vk::DeviceMemory,
    size_buffer: vk::Buffer,
    size_memory: vk::DeviceMemory,
    implicit_buffer: vk::Buffer,
    implicit_memory: vk::DeviceMemory,
    scratch_buffer: vk::Buffer,
    scratch_memory: vk::DeviceMemory,
    vertex_address: vk::DeviceAddress,
    index_address: vk::DeviceAddress,
    info_address: vk::DeviceAddress,
    count_address: vk::DeviceAddress,
    address_address: vk::DeviceAddress,
    size_address: vk::DeviceAddress,
    implicit_address: vk::DeviceAddress,
    scratch_address: vk::DeviceAddress,
    input: ClusterTriangleInputNv,
}

fn create_resources(
    instance: &ash::Instance,
    device: &ash::Device,
    found: &Found,
    get_sizes: FnGetClusterBuildSizes,
) -> Result<Resources, String> {
    let host_visible =
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    let device_local = vk::MemoryPropertyFlags::DEVICE_LOCAL;
    let vertex_format = vk::Format::R32G32B32_SFLOAT;
    let input = ClusterTriangleInputNv {
        s_type: STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_TRIANGLE_CLUSTER_INPUT_NV,
        p_next: std::ptr::null(),
        vertex_format: vertex_format.as_raw(),
        max_geometry_index_value: 0,
        max_cluster_unique_geometry_count: 1,
        max_cluster_triangle_count: 1,
        max_cluster_vertex_count: 3,
        max_total_triangle_count: 1,
        max_total_vertex_count: 3,
        min_position_truncate_bit_count: 0,
    };
    let input_info = ClusterInputInfoNv {
        s_type: STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_INPUT_INFO_NV,
        p_next: std::ptr::null(),
        max_acceleration_structure_count: 1,
        flags: vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE.as_raw(),
        op_type: OP_TYPE_BUILD_TRIANGLE_CLUSTER,
        op_mode: OP_MODE_IMPLICIT_DESTINATIONS,
        op_input: &input,
    };
    let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
    unsafe { get_sizes(device.handle(), &input_info, &mut sizes) };
    if sizes.acceleration_structure_size == 0 || sizes.build_scratch_size == 0 {
        return Err("cluster acceleration structure build sizes are zero".to_owned());
    }
    let vertex_alignment = 16u64;
    let (vertex_buffer, vertex_memory, vertex_base) = create_address_buffer(
        instance,
        found.physical,
        device,
        36 + vertex_alignment,
        ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
        host_visible,
    )?;
    let vertex_offset = align_up(vertex_base, vertex_alignment) - vertex_base;
    let vertex_address = vertex_base + vertex_offset;
    let vertices: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let vertex_bytes: Vec<u8> = vertices
        .iter()
        .flat_map(|vertex| vertex.iter().flat_map(|value| value.to_le_bytes()))
        .collect();
    write_mapped(device, vertex_memory, vertex_offset, &vertex_bytes)?;
    let index_alignment = 16u64;
    let (index_buffer, index_memory, index_base) = create_address_buffer(
        instance,
        found.physical,
        device,
        3 + index_alignment,
        ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
        host_visible,
    )?;
    let index_offset = align_up(index_base, index_alignment) - index_base;
    let index_address = index_base + index_offset;
    write_mapped(device, index_memory, index_offset, &[0u8, 1, 2])?;
    let mut entry = vec![0u8; 64];
    entry[0..4].copy_from_slice(&7u32.to_le_bytes());
    let packed = 1u32 | (3u32 << 9) | (1u32 << 24);
    entry[8..12].copy_from_slice(&packed.to_le_bytes());
    entry[12..16].copy_from_slice(&(4u32 << 29).to_le_bytes());
    entry[16..18].copy_from_slice(&1u16.to_le_bytes());
    entry[18..20].copy_from_slice(&12u16.to_le_bytes());
    entry[24..32].copy_from_slice(&index_address.to_le_bytes());
    entry[32..40].copy_from_slice(&vertex_address.to_le_bytes());
    let (info_buffer, info_memory, info_base) = create_address_buffer(
        instance,
        found.physical,
        device,
        64,
        ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
        host_visible,
    )?;
    write_mapped(device, info_memory, 0, &entry)?;
    let info_address = info_base;
    let (count_buffer, count_memory, count_address) = create_address_buffer(
        instance,
        found.physical,
        device,
        4,
        ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY,
        host_visible,
    )?;
    write_mapped(device, count_memory, 0, &1u32.to_le_bytes())?;
    let (address_buffer, address_memory, address_base) = create_address_buffer(
        instance,
        found.physical,
        device,
        16,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        device_local,
    )?;
    let address_address = address_base;
    let (size_buffer, size_memory, size_address) = create_address_buffer(
        instance,
        found.physical,
        device,
        16,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        device_local,
    )?;
    let implicit_alignment = u64::from(found.properties.cluster_byte_alignment.max(256));
    let (implicit_buffer, implicit_memory, implicit_base) = create_address_buffer(
        instance,
        found.physical,
        device,
        sizes.acceleration_structure_size + implicit_alignment,
        ACCELERATION_STRUCTURE_STORAGE,
        device_local,
    )?;
    let implicit_offset = align_up(implicit_base, implicit_alignment) - implicit_base;
    let implicit_address = implicit_base + implicit_offset;
    let scratch_alignment = u64::from(found.properties.cluster_scratch_byte_alignment.max(256));
    let (scratch_buffer, scratch_memory, scratch_base) = create_address_buffer(
        instance,
        found.physical,
        device,
        sizes.build_scratch_size + scratch_alignment,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        device_local,
    )?;
    let scratch_offset = align_up(scratch_base, scratch_alignment) - scratch_base;
    let scratch_address = scratch_base + scratch_offset;
    Ok(Resources {
        vertex_buffer,
        vertex_memory,
        index_buffer,
        index_memory,
        info_buffer,
        info_memory,
        count_buffer,
        count_memory,
        address_buffer,
        address_memory,
        size_buffer,
        size_memory,
        implicit_buffer,
        implicit_memory,
        scratch_buffer,
        scratch_memory,
        vertex_address,
        index_address,
        info_address,
        count_address,
        address_address,
        size_address,
        implicit_address,
        scratch_address,
        input,
    })
}

fn record_cluster_barrier(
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

fn record_cluster_build(
    device: &ash::Device,
    command: vk::CommandBuffer,
    resources: &Resources,
    cmd_cluster: FnCmdBuildClusterIndirect,
) {
    record_cluster_barrier(
        device,
        command,
        vk::PipelineStageFlags2::HOST,
        vk::AccessFlags2::HOST_WRITE,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD,
        ACCESS_ACCELERATION_STRUCTURE_READ,
    );
    let input_info = ClusterInputInfoNv {
        s_type: STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_INPUT_INFO_NV,
        p_next: std::ptr::null(),
        max_acceleration_structure_count: 1,
        flags: vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE.as_raw(),
        op_type: OP_TYPE_BUILD_TRIANGLE_CLUSTER,
        op_mode: OP_MODE_IMPLICIT_DESTINATIONS,
        op_input: &resources.input,
    };
    let info = ClusterCommandsInfoNv {
        s_type: STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_COMMANDS_INFO_NV,
        p_next: std::ptr::null(),
        input: input_info,
        dst_implicit_data: resources.implicit_address,
        scratch_data: resources.scratch_address,
        dst_addresses_array: StridedDeviceAddressRegion {
            device_address: resources.address_address,
            stride: 8,
            size: 8,
        },
        dst_sizes_array: StridedDeviceAddressRegion {
            device_address: resources.size_address,
            stride: 8,
            size: 8,
        },
        src_infos_array: StridedDeviceAddressRegion {
            device_address: resources.info_address,
            stride: 64,
            size: 64,
        },
        src_infos_count: resources.count_address,
        address_resolution_flags: 0,
    };
    unsafe { cmd_cluster(command, &info) };
    record_cluster_barrier(
        device,
        command,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD,
        ACCESS_ACCELERATION_STRUCTURE_WRITE,
        PIPELINE_STAGE_ACCELERATION_STRUCTURE_BUILD,
        ACCESS_ACCELERATION_STRUCTURE_READ,
    );
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(
        c"godray-vk-cluster-acceleration-structure-probe",
        vk::make_api_version(0, 1, 3, 0),
    )?;
    let found = find_physical(&instance, &surface_instance, surface)?;
    let mut vulkan13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    let mut vulkan12 = vk::PhysicalDeviceVulkan12Features {
        p_next: (&mut vulkan13 as *mut vk::PhysicalDeviceVulkan13Features).cast(),
        ..vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true)
    };
    let mut acceleration = vk::PhysicalDeviceAccelerationStructureFeaturesKHR {
        p_next: (&mut vulkan12 as *mut vk::PhysicalDeviceVulkan12Features).cast(),
        ..vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default().acceleration_structure(true)
    };
    let mut cluster = ClusterFeaturesNv {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_CLUSTER_ACCELERATION_STRUCTURE_FEATURES_NV,
        p_next: (&mut acceleration as *mut vk::PhysicalDeviceAccelerationStructureFeaturesKHR)
            .cast(),
        cluster_acceleration_structure: 1,
    };
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        ash::khr::acceleration_structure::NAME.as_ptr(),
        ash::khr::deferred_host_operations::NAME.as_ptr(),
        CLUSTER_EXTENSION.as_ptr(),
    ];
    let mut device_create =
        vk::DeviceCreateInfo::default().enabled_extension_names(&device_extensions);
    device_create.p_next = (&mut cluster as *mut ClusterFeaturesNv).cast();
    let (device, queue) =
        create_device(&instance, found.physical, found.queue_family, device_create)?;
    let get_sizes_pointer = unsafe {
        instance.get_device_proc_addr(
            device.handle(),
            c"vkGetClusterAccelerationStructureBuildSizesNV".as_ptr(),
        )
    }
    .ok_or_else(|| "vkGetClusterAccelerationStructureBuildSizesNV is unavailable".to_owned())?;
    let get_sizes: FnGetClusterBuildSizes = unsafe { std::mem::transmute(get_sizes_pointer) };
    let cmd_pointer = unsafe {
        instance.get_device_proc_addr(
            device.handle(),
            c"vkCmdBuildClusterAccelerationStructureIndirectNV".as_ptr(),
        )
    }
    .ok_or_else(|| "vkCmdBuildClusterAccelerationStructureIndirectNV is unavailable".to_owned())?;
    let cmd_cluster: FnCmdBuildClusterIndirect = unsafe { std::mem::transmute(cmd_pointer) };
    eprintln!("stage resources");
    let resources = create_resources(&instance, &device, &found, get_sizes)?;
    eprintln!("stage swapchain");
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let Swapchain {
        extent,
        handle: swapchain,
        views,
        render_pass,
        framebuffers,
        ..
    } = create_standard_swapchain(
        &device,
        &swapchain_device,
        &surface_instance,
        found.physical,
        surface,
    )?;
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
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    let mut first_frame = true;
    while running() {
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
            record_cluster_build(&device, command, &resources, cmd_cluster);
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
        for (buffer, memory) in [
            (resources.vertex_buffer, resources.vertex_memory),
            (resources.index_buffer, resources.index_memory),
            (resources.info_buffer, resources.info_memory),
            (resources.count_buffer, resources.count_memory),
            (resources.address_buffer, resources.address_memory),
            (resources.size_buffer, resources.size_memory),
            (resources.implicit_buffer, resources.implicit_memory),
            (resources.scratch_buffer, resources.scratch_memory),
        ] {
            device.destroy_buffer(buffer, None);
            device.free_memory(memory, None);
        }
        let _ = (
            resources.vertex_address,
            resources.index_address,
            resources.count_address,
            resources.implicit_address,
            resources.scratch_address,
        );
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

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
