use std::ffi::{CStr, c_void};

use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, create_device, create_standard_swapchain, find_memory_type,
    supports_extension, win32_context,
};

use ash::vk::{self, Handle};

const TENSORS_EXTENSION: &CStr = c"VK_ARM_tensors";
const CONTROLS_EXTENSION: &CStr = c"VK_ARM_tensor_controls";
const TENSOR_FEATURES_STRUCTURE_TYPE: i32 = 1_000_460_009;
const TENSOR_DESCRIPTION_STRUCTURE_TYPE: i32 = 1_000_460_006;
const TENSOR_CREATE_STRUCTURE_TYPE: i32 = 1_000_460_000;
const TENSOR_MEMORY_REQUIREMENTS_STRUCTURE_TYPE: i32 = 1_000_460_007;
const BIND_TENSOR_MEMORY_STRUCTURE_TYPE: i32 = 1_000_460_002;
const EXPLICIT_TILING_PROPERTIES_STRUCTURE_TYPE: i32 = 1_000_565_000;
const ROLLING_BACKING_STRUCTURE_TYPE: i32 = 1_000_565_001;
const TENSOR_USAGE_TRANSFER_SRC_ARM: u64 = 0x4;
const TILINGS: [u32; 5] = [
    1_000_565_000,
    1_000_565_001,
    1_000_565_002,
    1_000_565_003,
    1_000_565_004,
];

#[repr(C)]
struct TensorFeatures {
    s_type: i32,
    p_next: *const c_void,
    flags: [u32; 6],
}

#[repr(C)]
struct TensorExplicitTilingProperties {
    s_type: i32,
    p_next: *mut c_void,
    features: [u64; 5],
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
struct TensorRollingBacking {
    s_type: i32,
    p_next: *const c_void,
    wraps: [u32; 4],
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

type FnCreateTensor = unsafe extern "system" fn(
    vk::Device,
    *const TensorCreateInfo,
    *const c_void,
    *mut u64,
) -> vk::Result;
type FnDestroyTensor = unsafe extern "system" fn(vk::Device, u64, *const c_void);
type FnGetMemoryRequirements = unsafe extern "system" fn(
    vk::Device,
    *const TensorMemoryRequirementsInfo,
    *mut vk::MemoryRequirements2<'static>,
);
type FnBindTensorMemory =
    unsafe extern "system" fn(vk::Device, u32, *const BindTensorMemoryInfo) -> vk::Result;

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
    format: vk::Format,
    tiling: u32,
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        if !supports_extension(instance, physical, TENSORS_EXTENSION)
            || !supports_extension(instance, physical, CONTROLS_EXTENSION)
        {
            continue;
        }
        let Some(queue_family) = find_queue_family(instance, surface_instance, physical, surface)
        else {
            continue;
        };
        for format in [
            vk::Format::R8G8B8A8_UNORM,
            vk::Format::R16G16B16A16_SFLOAT,
            vk::Format::R32_SFLOAT,
        ] {
            let mut properties = TensorExplicitTilingProperties {
                s_type: EXPLICIT_TILING_PROPERTIES_STRUCTURE_TYPE,
                p_next: std::ptr::null_mut(),
                features: [0; 5],
            };
            let mut format_properties = vk::FormatProperties2 {
                p_next: (&mut properties as *mut TensorExplicitTilingProperties).cast(),
                ..Default::default()
            };
            unsafe {
                instance.get_physical_device_format_properties2(
                    physical,
                    format,
                    &mut format_properties,
                );
            }
            if let Some(index) = properties.features.iter().position(|value| *value != 0) {
                return Ok(Found {
                    physical,
                    queue_family,
                    format,
                    tiling: TILINGS[index],
                });
            }
        }
    }
    Err(format!(
        "tensor controls unsupported: no physical device exposes {} and {} with an explicit tiling format",
        TENSORS_EXTENSION.to_string_lossy(),
        CONTROLS_EXTENSION.to_string_lossy()
    ))
}

fn find_queue_family(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    physical: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
) -> Option<u32> {
    let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
    families.iter().enumerate().find_map(|(index, family)| {
        let present = unsafe {
            surface_instance.get_physical_device_surface_support(physical, index as u32, surface)
        }
        .unwrap_or(false);
        (family.queue_count >= 1
            && family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
            && present)
            .then_some(index as u32)
    })
}

fn load<T: Copy>(instance: &ash::Instance, device: vk::Device, name: &CStr) -> Result<T, String> {
    let pointer =
        unsafe { instance.get_device_proc_addr(device, name.as_ptr()) }.ok_or_else(|| {
            format!(
                "tensor controls unsupported: missing {}",
                name.to_string_lossy()
            )
        })?;
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(c"godray-vk-tensor-controls-probe", vk::API_VERSION_1_3)?;
    let found = find_physical(&instance, &surface_instance, surface)?;
    let mut features = TensorFeatures {
        s_type: TENSOR_FEATURES_STRUCTURE_TYPE,
        p_next: std::ptr::null(),
        flags: [0, 0, 0, 0, 0, 0],
    };
    let mut features2 = vk::PhysicalDeviceFeatures2 {
        p_next: (&mut features as *mut TensorFeatures).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(found.physical, &mut features2) };
    if features.flags[5] == 0 {
        return Err(
            "tensor controls unsupported: VK_ARM_tensors feature is not available".to_owned(),
        );
    }
    let tensor_features = TensorFeatures {
        s_type: TENSOR_FEATURES_STRUCTURE_TYPE,
        p_next: std::ptr::null(),
        flags: [features.flags[0], 0, 0, 0, 0, 1],
    };
    let extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        TENSORS_EXTENSION.as_ptr(),
        CONTROLS_EXTENSION.as_ptr(),
    ];
    let mut create = vk::DeviceCreateInfo::default().enabled_extension_names(&extensions);
    create.p_next = (&raw const tensor_features).cast();
    let (device, queue) = create_device(&instance, found.physical, found.queue_family, create)?;
    let create_tensor: FnCreateTensor = load(&instance, device.handle(), c"vkCreateTensorARM")?;
    let destroy_tensor: FnDestroyTensor = load(&instance, device.handle(), c"vkDestroyTensorARM")?;
    let requirements: FnGetMemoryRequirements = load(
        &instance,
        device.handle(),
        c"vkGetTensorMemoryRequirementsARM",
    )?;
    let bind_tensor: FnBindTensorMemory =
        load(&instance, device.handle(), c"vkBindTensorMemoryARM")?;
    let dimensions = [2i64, 32, 32, 32];
    let wraps = [2u32, 32, 16, 32];
    let description = TensorDescription {
        s_type: TENSOR_DESCRIPTION_STRUCTURE_TYPE,
        p_next: std::ptr::null(),
        tiling: found.tiling as i32,
        format: found.format.as_raw(),
        dimension_count: dimensions.len() as u32,
        p_dimensions: dimensions.as_ptr(),
        p_strides: std::ptr::null(),
        usage: TENSOR_USAGE_TRANSFER_SRC_ARM,
    };
    let rolling = TensorRollingBacking {
        s_type: ROLLING_BACKING_STRUCTURE_TYPE,
        p_next: std::ptr::null(),
        wraps,
    };
    let create_info = TensorCreateInfo {
        s_type: TENSOR_CREATE_STRUCTURE_TYPE,
        p_next: (&raw const rolling).cast(),
        flags: 0,
        p_description: &description,
        sharing_mode: vk::SharingMode::EXCLUSIVE.as_raw(),
        queue_family_index_count: 0,
        p_queue_family_indices: std::ptr::null(),
    };
    let mut tensor = 0u64;
    let result =
        unsafe { create_tensor(device.handle(), &create_info, std::ptr::null(), &mut tensor) };
    if result != vk::Result::SUCCESS {
        return Err(format!(
            "tensor controls unsupported: vkCreateTensorARM failed with {result:?}"
        ));
    }
    let request = TensorMemoryRequirementsInfo {
        s_type: TENSOR_MEMORY_REQUIREMENTS_STRUCTURE_TYPE,
        p_next: std::ptr::null(),
        tensor,
    };
    let mut memory_requirements = vk::MemoryRequirements2::default();
    unsafe { requirements(device.handle(), &request, &mut memory_requirements) };
    let memory_type = find_memory_type(
        &instance,
        found.physical,
        &memory_requirements.memory_requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )
    .or_else(|_| {
        find_memory_type(
            &instance,
            found.physical,
            &memory_requirements.memory_requirements,
            vk::MemoryPropertyFlags::empty(),
        )
    })
    .map_err(|error| format!("tensor controls unsupported: {error}"))?;
    let memory = unsafe {
        device
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(memory_requirements.memory_requirements.size.max(1))
                    .memory_type_index(memory_type),
                None,
            )
            .map_err(|error| format!("tensor memory: {error}"))?
    };
    let bind = BindTensorMemoryInfo {
        s_type: BIND_TENSOR_MEMORY_STRUCTURE_TYPE,
        p_next: std::ptr::null(),
        tensor,
        memory: memory.as_raw(),
        memory_offset: 0,
    };
    let result = unsafe { bind_tensor(device.handle(), 1, &bind) };
    if result != vk::Result::SUCCESS {
        return Err(format!(
            "tensor controls unsupported: vkBindTensorMemoryARM failed with {result:?}"
        ));
    }
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let Swapchain {
        handle: swapchain,
        render_pass,
        framebuffers,
        extent: swapchain_extent,
        ..
    } = create_standard_swapchain(
        &device,
        &swapchain_device,
        &surface_instance,
        found.physical,
        surface,
    )?;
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
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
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
                .reset_command_pool(command_pool, vk::CommandPoolResetFlags::empty())
                .map_err(|error| format!("reset command pool: {error}"))?;
            device
                .begin_command_buffer(
                    command_buffer,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("begin command buffer: {error}"))?;
            let color = if frames.is_multiple_of(2) {
                [0.25f32, 0.5, 0.75, 1.0]
            } else {
                [0.75f32, 0.5, 0.25, 1.0]
            };
            let clear = vk::ClearValue {
                color: vk::ClearColorValue { float32: color },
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
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(std::slice::from_ref(&acquire_semaphore))
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(std::slice::from_ref(&command_buffer))
                .signal_semaphores(std::slice::from_ref(&render_semaphore));
            device
                .queue_submit(queue, &[submit], vk::Fence::null())
                .map_err(|error| format!("submit: {error}"))?;
            let present = vk::PresentInfoKHR::default()
                .wait_semaphores(std::slice::from_ref(&render_semaphore))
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
        std::thread::sleep(std::time::Duration::from_millis(20));
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        device.device_wait_idle().ok();
        destroy_tensor(device.handle(), tensor, std::ptr::null());
        device.free_memory(memory, None);
        device.destroy_semaphore(acquire_semaphore, None);
        device.destroy_semaphore(render_semaphore, None);
        device.destroy_command_pool(command_pool, None);
        device.destroy_device(None);
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
