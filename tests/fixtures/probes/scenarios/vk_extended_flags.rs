use std::ffi::CStr;

use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, create_standard_swapchain, find_memory_type, supports_extension,
    win32_context,
};

use ash::vk::{self};

const EXTENDED_FLAGS_EXTENSION: &CStr = c"VK_KHR_extended_flags";
const ZERO_INITIALIZE_EXTENSION: &CStr = c"VK_EXT_zero_initialize_device_memory";
const EXTENDED_FLAGS_FEATURE_STRUCTURE_TYPE: i32 = 1_000_668_004;
const ZERO_INITIALIZE_FEATURE_STRUCTURE_TYPE: i32 = 1_000_620_000;
const IMAGE_CREATE_FLAGS_2_CREATE_INFO_KHR: i32 = 1_000_668_001;
const IMAGE_USAGE_FLAGS_2_CREATE_INFO_KHR: i32 = 1_000_668_002;
const IMAGE_VIEW_USAGE_2_CREATE_INFO_KHR: i32 = 1_000_668_003;
const ZERO_INITIALIZED_LAYOUT_EXT: i32 = 1_000_620_000;
const MEMORY_ALLOCATE_ZERO_INITIALIZE_BIT_EXT: u32 = 0x8;

#[repr(C)]
struct ExtendedFlagsFeatures {
    s_type: i32,
    p_next: *mut std::ffi::c_void,
    extended_flags: u32,
}

#[repr(C)]
struct ZeroInitializeFeatures {
    s_type: i32,
    p_next: *mut std::ffi::c_void,
    zero_initialize_device_memory: u32,
}

#[repr(C)]
struct ImageCreateFlags2CreateInfo {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    flags: u64,
}

#[repr(C)]
struct ImageUsageFlags2CreateInfo {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    usage: u64,
}

#[repr(C)]
struct ImageViewUsage2CreateInfo {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    usage: u64,
}

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        if !supports_extension(instance, physical, EXTENDED_FLAGS_EXTENSION)
            || !supports_extension(instance, physical, ZERO_INITIALIZE_EXTENSION)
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
            if family.queue_count >= 1
                && family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                && present
            {
                return Ok(Found {
                    physical,
                    queue_family: index as u32,
                });
            }
        }
    }
    Err(
        "extended flags and zero initialize device memory unsupported: no physical device exposes both extensions with graphics presentation"
            .to_owned(),
    )
}

fn create_image(
    device: &ash::Device,
    physical: vk::PhysicalDevice,
    instance: &ash::Instance,
    extent: [u32; 2],
    extended: bool,
) -> Result<(vk::Image, vk::DeviceMemory, vk::ImageView), String> {
    let view_formats = [vk::Format::R8G8B8A8_UNORM];
    let format_list = vk::ImageFormatListCreateInfo::default().view_formats(&view_formats);
    let mut flags2 = ImageCreateFlags2CreateInfo {
        s_type: IMAGE_CREATE_FLAGS_2_CREATE_INFO_KHR,
        p_next: std::ptr::null(),
        flags: u64::from(vk::ImageCreateFlags::MUTABLE_FORMAT.as_raw()),
    };
    let mut usage2 = ImageUsageFlags2CreateInfo {
        s_type: IMAGE_USAGE_FLAGS_2_CREATE_INFO_KHR,
        p_next: std::ptr::null(),
        usage: if extended {
            u64::from(
                vk::ImageUsageFlags::TRANSFER_DST.as_raw() | vk::ImageUsageFlags::SAMPLED.as_raw(),
            )
        } else {
            u64::from(
                vk::ImageUsageFlags::TRANSFER_DST.as_raw()
                    | vk::ImageUsageFlags::TRANSFER_SRC.as_raw()
                    | vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw(),
            )
        },
    };
    let mut create = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .extent(vk::Extent3D {
            width: extent[0],
            height: extent[1],
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    if extended {
        flags2.p_next = (&raw const format_list).cast();
        usage2.p_next = (&raw const flags2).cast();
        create.initial_layout = vk::ImageLayout::UNDEFINED;
        create.usage = vk::ImageUsageFlags::empty();
        create.p_next = (&raw const usage2).cast();
    } else {
        create.initial_layout = vk::ImageLayout::from_raw(ZERO_INITIALIZED_LAYOUT_EXT);
        create.usage = vk::ImageUsageFlags::from_raw(usage2.usage as u32);
    }
    let image = unsafe { device.create_image(&create, None) }
        .map_err(|error| format!("create image: {error}"))?;
    let requirements = unsafe { device.get_image_memory_requirements(image) };
    let memory_type = find_memory_type(
        instance,
        physical,
        &requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let mut allocate = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type);
    let flags = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::from_raw(
        if extended {
            0
        } else {
            MEMORY_ALLOCATE_ZERO_INITIALIZE_BIT_EXT
        },
    ));
    if !extended {
        allocate.p_next = (&raw const flags).cast();
    }
    let memory = unsafe { device.allocate_memory(&allocate, None) }
        .map_err(|error| format!("allocate image memory: {error}"))?;
    unsafe { device.bind_image_memory(image, memory, 0) }
        .map_err(|error| format!("bind image memory: {error}"))?;
    let view_usage = ImageViewUsage2CreateInfo {
        s_type: IMAGE_VIEW_USAGE_2_CREATE_INFO_KHR,
        p_next: std::ptr::null(),
        usage: u64::from(vk::ImageUsageFlags::SAMPLED.as_raw()),
    };
    let mut view_create = vk::ImageViewCreateInfo::default()
        .image(image)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });
    if extended {
        view_create.p_next = (&raw const view_usage).cast();
    }
    let view = unsafe { device.create_image_view(&view_create, None) }
        .map_err(|error| format!("create image view: {error}"))?;
    Ok((image, memory, view))
}

fn transition(
    device: &ash::Device,
    command_buffer: vk::CommandBuffer,
    image: vk::Image,
    old_layout: vk::ImageLayout,
    new_layout: vk::ImageLayout,
) {
    let barrier = vk::ImageMemoryBarrier2::default()
        .src_stage_mask(vk::PipelineStageFlags2::TOP_OF_PIPE)
        .dst_stage_mask(vk::PipelineStageFlags2::TRANSFER)
        .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
        .old_layout(old_layout)
        .new_layout(new_layout)
        .image(image)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });
    let dependency =
        vk::DependencyInfo::default().image_memory_barriers(std::slice::from_ref(&barrier));
    unsafe { device.cmd_pipeline_barrier2(command_buffer, &dependency) };
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(c"godray-vk-extended-flags-probe", (1 << 22) | (4 << 12))?;
    let found = find_physical(&instance, &surface_instance, surface)?;
    let mut extended = ExtendedFlagsFeatures {
        s_type: EXTENDED_FLAGS_FEATURE_STRUCTURE_TYPE,
        p_next: std::ptr::null_mut(),
        extended_flags: 0,
    };
    let mut zero = ZeroInitializeFeatures {
        s_type: ZERO_INITIALIZE_FEATURE_STRUCTURE_TYPE,
        p_next: std::ptr::null_mut(),
        zero_initialize_device_memory: 0,
    };
    let mut features = vk::PhysicalDeviceFeatures2 {
        p_next: (&mut extended as *mut ExtendedFlagsFeatures).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(found.physical, &mut features) };
    let mut features = vk::PhysicalDeviceFeatures2 {
        p_next: (&mut zero as *mut ZeroInitializeFeatures).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(found.physical, &mut features) };
    if extended.extended_flags == 0 || zero.zero_initialize_device_memory == 0 {
        return Err(
            "extended flags and zero initialize device memory unsupported: feature is not available"
                .to_owned(),
        );
    }
    extended.extended_flags = 1;
    zero.zero_initialize_device_memory = 1;
    let mut vulkan13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    zero.p_next = (&raw mut vulkan13).cast();
    extended.p_next = (&raw mut zero).cast();
    let priorities = [1.0f32];
    let queue_create = vk::DeviceQueueCreateInfo::default()
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities);
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        EXTENDED_FLAGS_EXTENSION.as_ptr(),
        ZERO_INITIALIZE_EXTENSION.as_ptr(),
    ];
    let mut device_create = vk::DeviceCreateInfo::default()
        .enabled_extension_names(&device_extensions)
        .queue_create_infos(std::slice::from_ref(&queue_create));
    device_create.p_next = (&raw const extended).cast();
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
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
    let extent = [16u32, 16u32];
    let (extended_image, extended_memory, extended_view) =
        create_image(&device, found.physical, &instance, extent, true)?;
    let (zero_image, zero_memory, zero_view) =
        create_image(&device, found.physical, &instance, extent, false)?;
    let acquire_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("acquire semaphore: {error}"))?;
    let render_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("render semaphore: {error}"))?;
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    let mut extended_layout = vk::ImageLayout::UNDEFINED;
    let mut zero_layout = vk::ImageLayout::from_raw(ZERO_INITIALIZED_LAYOUT_EXT);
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
            if extended_layout != vk::ImageLayout::TRANSFER_DST_OPTIMAL {
                transition(
                    &device,
                    command_buffer,
                    extended_image,
                    extended_layout,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                );
                extended_layout = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
            }
            let color = if frames.is_multiple_of(2) {
                [0.25f32, 0.5, 0.75, 1.0]
            } else {
                [0.75f32, 0.5, 0.25, 1.0]
            };
            let clear = vk::ClearColorValue { float32: color };
            let range = vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            };
            device.cmd_clear_color_image(
                command_buffer,
                extended_image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &clear,
                std::slice::from_ref(&range),
            );
            if zero_layout != vk::ImageLayout::GENERAL {
                transition(
                    &device,
                    command_buffer,
                    zero_image,
                    zero_layout,
                    vk::ImageLayout::GENERAL,
                );
                zero_layout = vk::ImageLayout::GENERAL;
            }
            let clear_value = vk::ClearValue {
                color: vk::ClearColorValue { float32: color },
            };
            let pass_begin = vk::RenderPassBeginInfo::default()
                .render_pass(render_pass)
                .framebuffer(framebuffers[image_index as usize])
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: swapchain_extent,
                })
                .clear_values(std::slice::from_ref(&clear_value));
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
        device.destroy_image_view(extended_view, None);
        device.destroy_image_view(zero_view, None);
        device.destroy_image(extended_image, None);
        device.destroy_image(zero_image, None);
        device.free_memory(extended_memory, None);
        device.free_memory(zero_memory, None);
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
