use crate::shader;
use crate::support::{pump_messages, running};
use crate::vk_support::{
    Win32Context, create_device, create_standard_swapchain, find_memory_type,
    has_extension_property, win32_context,
};
use ash::vk;
use ash::vk::Handle;
use std::ffi::{CStr, c_char, c_void};

const PIPELINE_BIND_POINT_DATA_GRAPH_ARM: i32 = 1_000_507_000;
const DESCRIPTOR_TYPE_TENSOR_ARM: i32 = 1_000_460_000;
const STRUCTURE_TYPE_TENSOR_CREATE_INFO_ARM: i32 = 1_000_460_000;
const STRUCTURE_TYPE_TENSOR_VIEW_CREATE_INFO_ARM: i32 = 1_000_460_001;
const STRUCTURE_TYPE_BIND_TENSOR_MEMORY_INFO_ARM: i32 = 1_000_460_002;
const STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET_TENSOR_ARM: i32 = 1_000_460_003;
const STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM: i32 = 1_000_460_006;
const STRUCTURE_TYPE_TENSOR_MEMORY_REQUIREMENTS_INFO_ARM: i32 = 1_000_460_007;
const STRUCTURE_TYPE_TENSOR_MEMORY_BARRIER_ARM: i32 = 1_000_460_008;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_TENSOR_FEATURES_ARM: i32 = 1_000_460_009;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_DATA_GRAPH_FEATURES_ARM: i32 = 1_000_507_006;
const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CREATE_INFO_ARM: i32 = 1_000_507_000;
const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_CREATE_INFO_ARM: i32 = 1_000_507_001;
const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_RESOURCE_INFO_ARM: i32 = 1_000_507_002;
const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_MEMORY_REQUIREMENTS_INFO_ARM: i32 = 1_000_507_004;
const STRUCTURE_TYPE_BIND_DATA_GRAPH_PIPELINE_SESSION_MEMORY_INFO_ARM: i32 = 1_000_507_005;
const STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SHADER_MODULE_CREATE_INFO_ARM: i32 = 1_000_507_007;
const TENSOR_USAGE_SHADER_BIT_ARM: u64 = 0x2;
const TENSOR_USAGE_DATA_GRAPH_BIT_ARM: u64 = 0x20;
const TENSOR_TILING_LINEAR_ARM: i32 = 1;
const PIPELINE_STAGE_2_DATA_GRAPH_BIT_ARM: u64 = 0x0000_0400_0000_0000;
const ACCESS_2_DATA_GRAPH_READ_BIT_ARM: u64 = 0x0000_8000_0000_0000;
const ACCESS_2_DATA_GRAPH_WRITE_BIT_ARM: u64 = 0x0001_0000_0000_0000;
const QUEUE_FAMILY_IGNORED: u32 = vk::QUEUE_FAMILY_IGNORED;

#[repr(C)]
struct TensorFeatures {
    s_type: i32,
    p_next: *mut c_void,
    flags: [u32; 6],
}

#[repr(C)]
struct DataGraphFeatures {
    s_type: i32,
    p_next: *mut c_void,
    flags: [u32; 5],
}

#[repr(C)]
struct TensorDescription {
    s_type: i32,
    p_next: *const c_void,
    tiling: i32,
    format: i32,
    dimension_count: u32,
    p_dimensions: *const i64,
    p_strides: *const i64,
    usage: u64,
}

#[repr(C)]
struct TensorCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    flags: u64,
    p_description: *const TensorDescription,
    sharing_mode: i32,
    queue_family_index_count: u32,
    p_queue_family_indices: *const u32,
}

#[repr(C)]
struct TensorViewCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    flags: u64,
    tensor: u64,
    format: i32,
}

#[repr(C)]
struct TensorMemoryRequirementsInfo {
    s_type: i32,
    p_next: *const c_void,
    tensor: u64,
}

#[repr(C)]
struct BindTensorMemoryInfo {
    s_type: i32,
    p_next: *const c_void,
    tensor: u64,
    memory: u64,
    memory_offset: u64,
}

#[repr(C)]
struct WriteDescriptorSetTensor {
    s_type: i32,
    p_next: *const c_void,
    tensor_view_count: u32,
    p_tensor_views: *const u64,
}

#[repr(C)]
struct TensorMemoryBarrier {
    s_type: i32,
    p_next: *const c_void,
    src_stage_mask: u64,
    src_access_mask: u64,
    dst_stage_mask: u64,
    dst_access_mask: u64,
    src_queue_family_index: u32,
    dst_queue_family_index: u32,
    tensor: u64,
}

#[repr(C)]
struct DataGraphPipelineShaderModuleCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    module: u64,
    p_name: *const c_char,
    p_specialization_info: *const c_void,
    constant_count: u32,
    p_constants: *const c_void,
}

#[repr(C)]
struct DataGraphPipelineResourceInfo {
    s_type: i32,
    p_next: *const c_void,
    descriptor_set: u32,
    binding: u32,
    array_element: u32,
}

#[repr(C)]
struct DataGraphPipelineCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    flags: u64,
    layout: u64,
    resource_info_count: u32,
    p_resource_infos: *const DataGraphPipelineResourceInfo,
}

#[repr(C)]
struct DataGraphPipelineSessionCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    flags: u64,
    data_graph_pipeline: u64,
}

#[repr(C)]
struct DataGraphSessionMemoryRequirementsInfo {
    s_type: i32,
    p_next: *const c_void,
    session: u64,
    bind_point: i32,
    object_index: u32,
}

#[repr(C)]
struct BindDataGraphSessionMemoryInfo {
    s_type: i32,
    p_next: *const c_void,
    session: u64,
    bind_point: i32,
    object_index: u32,
    memory: u64,
    memory_offset: u64,
}

type FnCreateTensor = unsafe extern "system" fn(
    vk::Device,
    *const TensorCreateInfo,
    *const c_void,
    *mut u64,
) -> vk::Result;
type FnDestroyTensor = unsafe extern "system" fn(vk::Device, u64, *const c_void);
type FnCreateTensorView = unsafe extern "system" fn(
    vk::Device,
    *const TensorViewCreateInfo,
    *const c_void,
    *mut u64,
) -> vk::Result;
type FnDestroyTensorView = unsafe extern "system" fn(vk::Device, u64, *const c_void);
type FnGetTensorMemoryRequirements = unsafe extern "system" fn(
    vk::Device,
    *const TensorMemoryRequirementsInfo,
    *mut vk::MemoryRequirements2<'static>,
);
type FnBindTensorMemory =
    unsafe extern "system" fn(vk::Device, u32, *const BindTensorMemoryInfo) -> vk::Result;
type FnCreateDataGraphPipelines = unsafe extern "system" fn(
    vk::Device,
    vk::DeferredOperationKHR,
    vk::PipelineCache,
    u32,
    *const DataGraphPipelineCreateInfo,
    *const c_void,
    *mut vk::Pipeline,
) -> vk::Result;
type FnCreateDataGraphSession = unsafe extern "system" fn(
    vk::Device,
    *const DataGraphPipelineSessionCreateInfo,
    *const c_void,
    *mut u64,
) -> vk::Result;
type FnDestroyDataGraphSession = unsafe extern "system" fn(vk::Device, u64, *const c_void);
type FnGetDataGraphSessionMemoryRequirements = unsafe extern "system" fn(
    vk::Device,
    *const DataGraphSessionMemoryRequirementsInfo,
    *mut vk::MemoryRequirements2<'static>,
);
type FnBindDataGraphSessionMemory =
    unsafe extern "system" fn(vk::Device, u32, *const BindDataGraphSessionMemoryInfo) -> vk::Result;
type FnCmdDispatchDataGraph = unsafe extern "system" fn(vk::CommandBuffer, u64, *const c_void);

struct Loaded {
    create_tensor: FnCreateTensor,
    destroy_tensor: FnDestroyTensor,
    create_tensor_view: FnCreateTensorView,
    destroy_tensor_view: FnDestroyTensorView,
    tensor_requirements: FnGetTensorMemoryRequirements,
    bind_tensor: FnBindTensorMemory,
    create_pipeline: FnCreateDataGraphPipelines,
    create_session: FnCreateDataGraphSession,
    destroy_session: FnDestroyDataGraphSession,
    session_requirements: FnGetDataGraphSessionMemoryRequirements,
    bind_session: FnBindDataGraphSessionMemory,
    dispatch: FnCmdDispatchDataGraph,
}

fn load_function<F: Copy>(
    instance: &ash::Instance,
    device: vk::Device,
    name: &CStr,
) -> Result<F, String> {
    let pointer = unsafe { instance.get_device_proc_addr(device, name.as_ptr()) }
        .ok_or_else(|| format!("data graph unsupported: missing {}", name.to_string_lossy()))?;
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<(vk::PhysicalDevice, u32), String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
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
            if family.queue_count > 0
                && family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                && present
            {
                return Ok((physical, index as u32));
            }
        }
    }
    Err("data graph unsupported: no graphics presenting Vulkan device".to_owned())
}

fn create_shader_module(device: &ash::Device, code: &[u8]) -> Result<vk::ShaderModule, String> {
    if !code.len().is_multiple_of(4) || code.is_empty() {
        return Err("data graph shader is not aligned SPIR-V".to_owned());
    }
    let words: Vec<u32> = code
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect();
    unsafe {
        device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None)
    }
    .map_err(|error| format!("data graph shader module: {error}"))
}

struct Tensor {
    handle: u64,
    view: u64,
    memory: vk::DeviceMemory,
}

fn create_tensor(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    loaded: &Loaded,
    dimensions: &[i64],
    tiling: i32,
    usage: u64,
    memory_flags: vk::MemoryPropertyFlags,
    content: Option<&[f32]>,
) -> Result<Tensor, String> {
    let format = vk::Format::R32_SFLOAT.as_raw();
    let description = TensorDescription {
        s_type: STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM,
        p_next: std::ptr::null(),
        tiling,
        format,
        dimension_count: dimensions.len() as u32,
        p_dimensions: dimensions.as_ptr(),
        p_strides: std::ptr::null(),
        usage,
    };
    let create_info = TensorCreateInfo {
        s_type: STRUCTURE_TYPE_TENSOR_CREATE_INFO_ARM,
        p_next: std::ptr::null(),
        flags: 0,
        p_description: &description,
        sharing_mode: vk::SharingMode::EXCLUSIVE.as_raw(),
        queue_family_index_count: 0,
        p_queue_family_indices: std::ptr::null(),
    };
    let mut handle = 0u64;
    let result = unsafe {
        (loaded.create_tensor)(device.handle(), &create_info, std::ptr::null(), &mut handle)
    };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkCreateTensorARM failed: {result:?}"));
    }
    let request = TensorMemoryRequirementsInfo {
        s_type: STRUCTURE_TYPE_TENSOR_MEMORY_REQUIREMENTS_INFO_ARM,
        p_next: std::ptr::null(),
        tensor: handle,
    };
    let mut requirements = vk::MemoryRequirements2::default();
    unsafe { (loaded.tensor_requirements)(device.handle(), &request, &mut requirements) };
    let memory_type = find_memory_type(
        instance,
        physical,
        &requirements.memory_requirements,
        memory_flags,
    )?;
    let memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.memory_requirements.size.max(1))
                .memory_type_index(memory_type),
            None,
        )
    }
    .map_err(|error| format!("tensor memory: {error}"))?;
    let bind_info = BindTensorMemoryInfo {
        s_type: STRUCTURE_TYPE_BIND_TENSOR_MEMORY_INFO_ARM,
        p_next: std::ptr::null(),
        tensor: handle,
        memory: memory.as_raw(),
        memory_offset: 0,
    };
    let result = unsafe { (loaded.bind_tensor)(device.handle(), 1, &bind_info) };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkBindTensorMemoryARM failed: {result:?}"));
    }
    if let Some(values) = content {
        let mapped =
            unsafe { device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()) }
                .map_err(|error| format!("map tensor memory: {error}"))?;
        unsafe {
            std::ptr::copy_nonoverlapping(values.as_ptr(), mapped.cast::<f32>(), values.len());
            device.unmap_memory(memory);
        }
    }
    let view_info = TensorViewCreateInfo {
        s_type: STRUCTURE_TYPE_TENSOR_VIEW_CREATE_INFO_ARM,
        p_next: std::ptr::null(),
        flags: 0,
        tensor: handle,
        format,
    };
    let mut view = 0u64;
    let result = unsafe {
        (loaded.create_tensor_view)(device.handle(), &view_info, std::ptr::null(), &mut view)
    };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkCreateTensorViewARM failed: {result:?}"));
    }
    Ok(Tensor {
        handle,
        view,
        memory,
    })
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(c"godray-vk-data-graph-probe", vk::API_VERSION_1_3)?;
    let (physical, queue_family) = find_physical(&instance, &surface_instance, surface)?;
    let properties = unsafe { instance.enumerate_device_extension_properties(physical) }
        .map_err(|error| format!("device extensions: {error}"))?;
    for extension in [
        c"VK_KHR_swapchain",
        c"VK_ARM_tensors",
        c"VK_ARM_data_graph",
        c"VK_KHR_maintenance5",
        c"VK_KHR_deferred_host_operations",
    ] {
        if !has_extension_property(&properties, extension) {
            return Err(format!(
                "data graph unsupported: missing {}",
                extension.to_string_lossy()
            ));
        }
    }
    let mut queried_tensor = TensorFeatures {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_TENSOR_FEATURES_ARM,
        p_next: std::ptr::null_mut(),
        flags: [0; 6],
    };
    let mut queried_data_graph = DataGraphFeatures {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_DATA_GRAPH_FEATURES_ARM,
        p_next: (&raw mut queried_tensor).cast(),
        flags: [0; 5],
    };
    let mut queried_vulkan13 = vk::PhysicalDeviceVulkan13Features {
        p_next: (&raw mut queried_data_graph).cast(),
        ..Default::default()
    };
    let mut queried_vulkan12 = vk::PhysicalDeviceVulkan12Features {
        p_next: (&raw mut queried_vulkan13).cast(),
        ..Default::default()
    };
    let mut features = vk::PhysicalDeviceFeatures2 {
        p_next: (&raw mut queried_vulkan12).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(physical, &mut features) };
    if queried_tensor.flags[1] == 0
        || queried_tensor.flags[5] == 0
        || queried_data_graph.flags[0] == 0
        || queried_data_graph.flags[4] == 0
    {
        return Err(
            "data graph unsupported: VK_ARM_tensors or VK_ARM_data_graph required features missing"
                .to_owned(),
        );
    }
    if queried_vulkan13.synchronization2 == 0 {
        return Err("data graph unsupported: synchronization2 feature missing".to_owned());
    }
    let data_graph_features = DataGraphFeatures {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_DATA_GRAPH_FEATURES_ARM,
        p_next: std::ptr::null_mut(),
        flags: [
            1,
            queried_data_graph.flags[1],
            queried_data_graph.flags[2],
            queried_data_graph.flags[3],
            1,
        ],
    };
    let tensor_features = TensorFeatures {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_TENSOR_FEATURES_ARM,
        p_next: std::ptr::from_ref(&data_graph_features).cast_mut().cast(),
        flags: [
            queried_tensor.flags[0],
            1,
            queried_tensor.flags[2],
            queried_tensor.flags[3],
            queried_tensor.flags[4],
            1,
        ],
    };
    let vulkan13 = vk::PhysicalDeviceVulkan13Features {
        p_next: std::ptr::from_ref(&tensor_features).cast_mut().cast(),
        synchronization2: vk::TRUE,
        ..Default::default()
    };
    let vulkan12 = vk::PhysicalDeviceVulkan12Features {
        p_next: std::ptr::from_ref(&vulkan13).cast_mut().cast(),
        ..Default::default()
    };
    let extensions = [
        c"VK_KHR_swapchain".as_ptr(),
        c"VK_ARM_tensors".as_ptr(),
        c"VK_ARM_data_graph".as_ptr(),
        c"VK_KHR_maintenance5".as_ptr(),
        c"VK_KHR_deferred_host_operations".as_ptr(),
    ];
    let mut create_info = vk::DeviceCreateInfo::default().enabled_extension_names(&extensions);
    create_info.p_next = (&raw const vulkan12).cast();
    let (device, queue) = create_device(&instance, physical, queue_family, create_info)?;
    let loaded = Loaded {
        create_tensor: load_function(&instance, device.handle(), c"vkCreateTensorARM")?,
        destroy_tensor: load_function(&instance, device.handle(), c"vkDestroyTensorARM")?,
        create_tensor_view: load_function(&instance, device.handle(), c"vkCreateTensorViewARM")?,
        destroy_tensor_view: load_function(&instance, device.handle(), c"vkDestroyTensorViewARM")?,
        tensor_requirements: load_function(
            &instance,
            device.handle(),
            c"vkGetTensorMemoryRequirementsARM",
        )?,
        bind_tensor: load_function(&instance, device.handle(), c"vkBindTensorMemoryARM")?,
        create_pipeline: load_function(
            &instance,
            device.handle(),
            c"vkCreateDataGraphPipelinesARM",
        )?,
        create_session: load_function(
            &instance,
            device.handle(),
            c"vkCreateDataGraphPipelineSessionARM",
        )?,
        destroy_session: load_function(
            &instance,
            device.handle(),
            c"vkDestroyDataGraphPipelineSessionARM",
        )?,
        session_requirements: load_function(
            &instance,
            device.handle(),
            c"vkGetDataGraphPipelineSessionMemoryRequirementsARM",
        )?,
        bind_session: load_function(
            &instance,
            device.handle(),
            c"vkBindDataGraphPipelineSessionMemoryARM",
        )?,
        dispatch: load_function(&instance, device.handle(), c"vkCmdDispatchDataGraphARM")?,
    };
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let swapchain = create_standard_swapchain(
        &device,
        &swapchain_device,
        &surface_instance,
        physical,
        surface,
    )?;

    let tensor_type = vk::DescriptorType::from_raw(DESCRIPTOR_TYPE_TENSOR_ARM);
    let bindings = [
        vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(tensor_type)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::ALL),
        vk::DescriptorSetLayoutBinding::default()
            .binding(1)
            .descriptor_type(tensor_type)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::ALL),
    ];
    let set_layout = unsafe {
        device.create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
            None,
        )
    }
    .map_err(|error| format!("data graph descriptor set layout: {error}"))?;
    let pipeline_layout = unsafe {
        device.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo::default().set_layouts(std::slice::from_ref(&set_layout)),
            None,
        )
    }
    .map_err(|error| format!("data graph pipeline layout: {error}"))?;
    let shader_code = shader::bytecode("vk_data_graph")?;
    let module = create_shader_module(&device, &shader_code)?;

    let input_dimensions = [1i64, 10, 10, 3];
    let mut input_values = Vec::with_capacity(300);
    for y in 0..10 {
        let v = y as f32 / 10.0;
        for x in 0..10 {
            let u = x as f32 / 10.0;
            input_values.extend_from_slice(&[u, 1.0 - u, v]);
        }
    }
    let input = create_tensor(
        &instance,
        physical,
        &device,
        &loaded,
        &input_dimensions,
        TENSOR_TILING_LINEAR_ARM,
        TENSOR_USAGE_SHADER_BIT_ARM | TENSOR_USAGE_DATA_GRAPH_BIT_ARM,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        Some(&input_values),
    )?;
    let output_dimensions = [1i64, 5, 5, 3];
    let output = create_tensor(
        &instance,
        physical,
        &device,
        &loaded,
        &output_dimensions,
        0,
        TENSOR_USAGE_SHADER_BIT_ARM | TENSOR_USAGE_DATA_GRAPH_BIT_ARM,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
        None,
    )?;

    let input_desc = TensorDescription {
        s_type: STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM,
        p_next: std::ptr::null(),
        tiling: TENSOR_TILING_LINEAR_ARM,
        format: vk::Format::R32_SFLOAT.as_raw(),
        dimension_count: input_dimensions.len() as u32,
        p_dimensions: input_dimensions.as_ptr(),
        p_strides: std::ptr::null(),
        usage: TENSOR_USAGE_SHADER_BIT_ARM | TENSOR_USAGE_DATA_GRAPH_BIT_ARM,
    };
    let output_desc = TensorDescription {
        s_type: STRUCTURE_TYPE_TENSOR_DESCRIPTION_ARM,
        p_next: std::ptr::null(),
        tiling: 0,
        format: vk::Format::R32_SFLOAT.as_raw(),
        dimension_count: output_dimensions.len() as u32,
        p_dimensions: output_dimensions.as_ptr(),
        p_strides: std::ptr::null(),
        usage: TENSOR_USAGE_SHADER_BIT_ARM | TENSOR_USAGE_DATA_GRAPH_BIT_ARM,
    };
    let resources = [
        DataGraphPipelineResourceInfo {
            s_type: STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_RESOURCE_INFO_ARM,
            p_next: (&raw const input_desc).cast(),
            descriptor_set: 0,
            binding: 0,
            array_element: 0,
        },
        DataGraphPipelineResourceInfo {
            s_type: STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_RESOURCE_INFO_ARM,
            p_next: (&raw const output_desc).cast(),
            descriptor_set: 0,
            binding: 1,
            array_element: 0,
        },
    ];
    let shader_info = DataGraphPipelineShaderModuleCreateInfo {
        s_type: STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SHADER_MODULE_CREATE_INFO_ARM,
        p_next: std::ptr::null(),
        module: module.as_raw(),
        p_name: c"main".as_ptr(),
        p_specialization_info: std::ptr::null(),
        constant_count: 0,
        p_constants: std::ptr::null(),
    };
    let pipeline_info = DataGraphPipelineCreateInfo {
        s_type: STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_CREATE_INFO_ARM,
        p_next: (&raw const shader_info).cast(),
        flags: 0,
        layout: pipeline_layout.as_raw(),
        resource_info_count: resources.len() as u32,
        p_resource_infos: resources.as_ptr(),
    };
    let mut pipeline = vk::Pipeline::null();
    let result = unsafe {
        (loaded.create_pipeline)(
            device.handle(),
            vk::DeferredOperationKHR::null(),
            vk::PipelineCache::null(),
            1,
            &pipeline_info,
            std::ptr::null(),
            &mut pipeline,
        )
    };
    if result != vk::Result::SUCCESS {
        return Err(format!("vkCreateDataGraphPipelinesARM failed: {result:?}"));
    }
    let session_info = DataGraphPipelineSessionCreateInfo {
        s_type: STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_CREATE_INFO_ARM,
        p_next: std::ptr::null(),
        flags: 0,
        data_graph_pipeline: pipeline.as_raw(),
    };
    let mut session = 0u64;
    let result = unsafe {
        (loaded.create_session)(
            device.handle(),
            &session_info,
            std::ptr::null(),
            &mut session,
        )
    };
    if result != vk::Result::SUCCESS {
        return Err(format!(
            "vkCreateDataGraphPipelineSessionARM failed: {result:?}"
        ));
    }
    let requirements_info = DataGraphSessionMemoryRequirementsInfo {
        s_type: STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_MEMORY_REQUIREMENTS_INFO_ARM,
        p_next: std::ptr::null(),
        session,
        bind_point: 0,
        object_index: 0,
    };
    let mut session_requirements = vk::MemoryRequirements2::default();
    unsafe {
        (loaded.session_requirements)(
            device.handle(),
            &requirements_info,
            &mut session_requirements,
        )
    };
    let mut session_memory = vk::DeviceMemory::null();
    if session_requirements.memory_requirements.size > 0 {
        let memory_type = find_memory_type(
            &instance,
            physical,
            &session_requirements.memory_requirements,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )?;
        session_memory = unsafe {
            device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(session_requirements.memory_requirements.size)
                    .memory_type_index(memory_type),
                None,
            )
        }
        .map_err(|error| format!("data graph session memory: {error}"))?;
        let bind_info = BindDataGraphSessionMemoryInfo {
            s_type: STRUCTURE_TYPE_BIND_DATA_GRAPH_PIPELINE_SESSION_MEMORY_INFO_ARM,
            p_next: std::ptr::null(),
            session,
            bind_point: 0,
            object_index: 0,
            memory: session_memory.as_raw(),
            memory_offset: 0,
        };
        let result = unsafe { (loaded.bind_session)(device.handle(), 1, &bind_info) };
        if result != vk::Result::SUCCESS {
            return Err(format!(
                "vkBindDataGraphPipelineSessionMemoryARM failed: {result:?}"
            ));
        }
    }
    let pool_sizes = [vk::DescriptorPoolSize {
        ty: tensor_type,
        descriptor_count: 2,
    }];
    let descriptor_pool = unsafe {
        device.create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo::default()
                .pool_sizes(&pool_sizes)
                .max_sets(1),
            None,
        )
    }
    .map_err(|error| format!("data graph descriptor pool: {error}"))?;
    let descriptor_set = unsafe {
        device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(descriptor_pool)
                .set_layouts(std::slice::from_ref(&set_layout)),
        )
    }
    .map_err(|error| format!("data graph descriptor set: {error}"))?[0];
    let input_views = [input.view];
    let output_views = [output.view];
    let input_tensor_write = WriteDescriptorSetTensor {
        s_type: STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET_TENSOR_ARM,
        p_next: std::ptr::null(),
        tensor_view_count: 1,
        p_tensor_views: input_views.as_ptr(),
    };
    let output_tensor_write = WriteDescriptorSetTensor {
        s_type: STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET_TENSOR_ARM,
        p_next: std::ptr::null(),
        tensor_view_count: 1,
        p_tensor_views: output_views.as_ptr(),
    };
    let mut writes = [
        vk::WriteDescriptorSet::default()
            .dst_set(descriptor_set)
            .dst_binding(0)
            .descriptor_type(tensor_type)
            .descriptor_count(1),
        vk::WriteDescriptorSet::default()
            .dst_set(descriptor_set)
            .dst_binding(1)
            .descriptor_type(tensor_type)
            .descriptor_count(1),
    ];
    writes[0].p_next = (&raw const input_tensor_write).cast();
    writes[1].p_next = (&raw const output_tensor_write).cast();
    unsafe { device.update_descriptor_sets(&writes, &[]) };

    let command_pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(queue_family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
            None,
        )
    }
    .map_err(|error| format!("data graph command pool: {error}"))?;
    let command = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("data graph command buffer: {error}"))?[0];
    let acquire = unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
        .map_err(|error| format!("data graph acquire semaphore: {error}"))?;
    let rendered = unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
        .map_err(|error| format!("data graph render semaphore: {error}"))?;
    let bind_point = vk::PipelineBindPoint::from_raw(PIPELINE_BIND_POINT_DATA_GRAPH_ARM);
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
        pump_messages();
        let (image_index, _) = unsafe {
            swapchain_device.acquire_next_image(
                swapchain.handle,
                u64::MAX,
                acquire,
                vk::Fence::null(),
            )
        }
        .map_err(|error| format!("data graph acquire: {error}"))?;
        unsafe {
            device
                .reset_command_pool(command_pool, vk::CommandPoolResetFlags::empty())
                .map_err(|error| format!("data graph reset command pool: {error}"))?;
            device
                .begin_command_buffer(
                    command,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("data graph begin command buffer: {error}"))?;
            let clear = vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.1, 0.2, 0.3, 1.0],
                },
            };
            let begin = vk::RenderPassBeginInfo::default()
                .render_pass(swapchain.render_pass)
                .framebuffer(swapchain.framebuffers[image_index as usize])
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: swapchain.extent,
                })
                .clear_values(std::slice::from_ref(&clear));
            device.cmd_begin_render_pass(command, &begin, vk::SubpassContents::INLINE);
            device.cmd_end_render_pass(command);
            device.cmd_bind_pipeline(command, bind_point, pipeline);
            device.cmd_bind_descriptor_sets(
                command,
                bind_point,
                pipeline_layout,
                0,
                std::slice::from_ref(&descriptor_set),
                &[],
            );
            (loaded.dispatch)(command, session, std::ptr::null());
            let tensor_barrier = TensorMemoryBarrier {
                s_type: STRUCTURE_TYPE_TENSOR_MEMORY_BARRIER_ARM,
                p_next: std::ptr::null(),
                src_stage_mask: PIPELINE_STAGE_2_DATA_GRAPH_BIT_ARM,
                src_access_mask: ACCESS_2_DATA_GRAPH_WRITE_BIT_ARM,
                dst_stage_mask: PIPELINE_STAGE_2_DATA_GRAPH_BIT_ARM,
                dst_access_mask: ACCESS_2_DATA_GRAPH_READ_BIT_ARM
                    | ACCESS_2_DATA_GRAPH_WRITE_BIT_ARM,
                src_queue_family_index: QUEUE_FAMILY_IGNORED,
                dst_queue_family_index: QUEUE_FAMILY_IGNORED,
                tensor: output.handle,
            };
            let dependency = vk::DependencyInfo {
                p_next: (&raw const tensor_barrier).cast(),
                ..Default::default()
            };
            device.cmd_pipeline_barrier2(command, &dependency);
            device
                .end_command_buffer(command)
                .map_err(|error| format!("data graph end command buffer: {error}"))?;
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
                .map_err(|error| format!("data graph queue submit: {error}"))?;
            let present = vk::PresentInfoKHR::default()
                .wait_semaphores(&signal)
                .swapchains(std::slice::from_ref(&swapchain.handle))
                .image_indices(std::slice::from_ref(&image_index));
            match swapchain_device.queue_present(queue, &present) {
                Ok(_) | Err(vk::Result::SUBOPTIMAL_KHR) => {}
                Err(error) => return Err(format!("data graph present: {error}")),
            }
            device
                .queue_wait_idle(queue)
                .map_err(|error| format!("data graph queue idle: {error}"))?;
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        device.device_wait_idle().ok();
        device.destroy_semaphore(acquire, None);
        device.destroy_semaphore(rendered, None);
        device.destroy_command_pool(command_pool, None);
        (loaded.destroy_session)(device.handle(), session, std::ptr::null());
        if !session_memory.is_null() {
            device.free_memory(session_memory, None);
        }
        device.destroy_pipeline(pipeline, None);
        device.destroy_shader_module(module, None);
        device.destroy_pipeline_layout(pipeline_layout, None);
        device.destroy_descriptor_pool(descriptor_pool, None);
        device.destroy_descriptor_set_layout(set_layout, None);
        (loaded.destroy_tensor_view)(device.handle(), input.view, std::ptr::null());
        (loaded.destroy_tensor_view)(device.handle(), output.view, std::ptr::null());
        (loaded.destroy_tensor)(device.handle(), input.handle, std::ptr::null());
        (loaded.destroy_tensor)(device.handle(), output.handle, std::ptr::null());
        device.free_memory(input.memory, None);
        device.free_memory(output.memory, None);
        for framebuffer in swapchain.framebuffers {
            device.destroy_framebuffer(framebuffer, None);
        }
        device.destroy_render_pass(swapchain.render_pass, None);
        for view in swapchain.views {
            device.destroy_image_view(view, None);
        }
        swapchain_device.destroy_swapchain(swapchain.handle, None);
        device.destroy_device(None);
        surface_instance.destroy_surface(surface, None);
    }
    Ok(())
}

pub fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("probe error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
