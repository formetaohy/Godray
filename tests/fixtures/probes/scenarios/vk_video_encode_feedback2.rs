use std::ffi::{CStr, c_void};

use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, create_device, create_standard_swapchain, supports_extension,
    win32_context,
};

use ash::vk;

const FEEDBACK2_EXTENSION: &CStr = c"VK_KHR_video_encode_feedback2";
const FEEDBACK2_FEATURES_STRUCTURE_TYPE: i32 = 1_000_598_000;
const FEEDBACK2_CAPABILITIES_STRUCTURE_TYPE: i32 = 1_000_598_001;
const PER_PARTITION_FEEDBACK_CREATE_INFO: i32 = 1_000_598_002;
const QUERY_POOL_FEEDBACK_CREATE_INFO: i32 = 1_000_299_005;
const QUERY_TYPE_VIDEO_ENCODE_FEEDBACK: i32 = 1_000_299_000;

#[repr(C)]
struct Feedback2Features {
    s_type: i32,
    p_next: *const c_void,
    video_encode_feedback2: u32,
}

#[repr(C)]
struct Feedback2Capabilities {
    s_type: i32,
    p_next: *mut c_void,
    max_per_partition_feedback_entries: u32,
    supported_per_partition_feedback_flags: u32,
}

#[repr(C)]
struct QueryPoolFeedbackCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    encode_feedback_flags: u32,
}

#[repr(C)]
struct QueryPoolPerPartitionFeedbackCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    max_per_partition_feedback_entries: u32,
    per_partition_encode_feedback_flags: u32,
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
        if !supports_extension(instance, physical, ash::khr::video_queue::NAME)
            || !supports_extension(instance, physical, ash::khr::video_encode_queue::NAME)
            || !supports_extension(instance, physical, ash::khr::video_encode_h264::NAME)
            || !supports_extension(instance, physical, FEEDBACK2_EXTENSION)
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
    Err(format!(
        "video encode feedback2 unsupported: no graphics presenting physical device exposes the required video encode extensions and {}",
        FEEDBACK2_EXTENSION.to_string_lossy()
    ))
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(
        c"godray-vk-video-encode-feedback2-probe",
        vk::API_VERSION_1_3,
    )?;
    let found = find_physical(&instance, &surface_instance, surface)?;
    let mut feedback_features = Feedback2Features {
        s_type: FEEDBACK2_FEATURES_STRUCTURE_TYPE,
        p_next: std::ptr::null(),
        video_encode_feedback2: 0,
    };
    let mut features = vk::PhysicalDeviceFeatures2 {
        p_next: (&mut feedback_features as *mut Feedback2Features).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(found.physical, &mut features) };
    if feedback_features.video_encode_feedback2 == 0 {
        return Err(format!(
            "video encode feedback2 unsupported: {} feature is not available",
            FEEDBACK2_EXTENSION.to_string_lossy()
        ));
    }
    let h264_profile = vk::VideoEncodeH264ProfileInfoKHR::default().std_profile_idc(77);
    let mut query_profile = vk::VideoProfileInfoKHR::default()
        .video_codec_operation(vk::VideoCodecOperationFlagsKHR::from_raw(0x0001_0000))
        .chroma_subsampling(vk::VideoChromaSubsamplingFlagsKHR::TYPE_420)
        .luma_bit_depth(vk::VideoComponentBitDepthFlagsKHR::TYPE_8)
        .chroma_bit_depth(vk::VideoComponentBitDepthFlagsKHR::TYPE_8);
    query_profile.p_next = (&raw const h264_profile).cast();
    let mut feedback_capabilities = Feedback2Capabilities {
        s_type: FEEDBACK2_CAPABILITIES_STRUCTURE_TYPE,
        p_next: std::ptr::null_mut(),
        max_per_partition_feedback_entries: 0,
        supported_per_partition_feedback_flags: 0,
    };
    let mut encode_capabilities = vk::VideoEncodeCapabilitiesKHR {
        p_next: (&mut feedback_capabilities as *mut Feedback2Capabilities).cast(),
        ..Default::default()
    };
    let mut capabilities = vk::VideoCapabilitiesKHR {
        p_next: (&mut encode_capabilities as *mut vk::VideoEncodeCapabilitiesKHR).cast(),
        ..Default::default()
    };
    let video_queue = ash::khr::video_queue::Instance::new(&entry, &instance);
    let result = unsafe {
        (video_queue.fp().get_physical_device_video_capabilities_khr)(
            found.physical,
            &query_profile,
            &mut capabilities,
        )
    };
    if result != vk::Result::SUCCESS {
        return Err(format!(
            "video encode feedback2 unsupported: H.264 encode profile capabilities failed with {result:?}"
        ));
    }
    if feedback_capabilities.max_per_partition_feedback_entries == 0
        || feedback_capabilities.supported_per_partition_feedback_flags == 0
        || encode_capabilities
            .supported_encode_feedback_flags
            .is_empty()
    {
        return Err(
            "video encode feedback2 unsupported: the H.264 encode profile reports no feedback values"
                .to_owned(),
        );
    }
    let mut feedback_features = Feedback2Features {
        s_type: FEEDBACK2_FEATURES_STRUCTURE_TYPE,
        p_next: std::ptr::null(),
        video_encode_feedback2: 1,
    };
    let mut vulkan13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    vulkan13.p_next = (&mut feedback_features as *mut Feedback2Features).cast();
    let extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        ash::khr::video_queue::NAME.as_ptr(),
        ash::khr::video_encode_queue::NAME.as_ptr(),
        ash::khr::video_encode_h264::NAME.as_ptr(),
        FEEDBACK2_EXTENSION.as_ptr(),
    ];
    let mut create = vk::DeviceCreateInfo::default().enabled_extension_names(&extensions);
    create.p_next = (&raw const vulkan13).cast();
    let (device, queue) = create_device(&instance, found.physical, found.queue_family, create)?;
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
    let feedback_flags = encode_capabilities.supported_encode_feedback_flags.as_raw();
    let per_partition_flags = feedback_capabilities.supported_per_partition_feedback_flags;
    let max_entries = feedback_capabilities.max_per_partition_feedback_entries;
    let per_partition = QueryPoolPerPartitionFeedbackCreateInfo {
        s_type: PER_PARTITION_FEEDBACK_CREATE_INFO,
        p_next: std::ptr::null(),
        max_per_partition_feedback_entries: max_entries.min(1),
        per_partition_encode_feedback_flags: per_partition_flags,
    };
    let feedback = QueryPoolFeedbackCreateInfo {
        s_type: QUERY_POOL_FEEDBACK_CREATE_INFO,
        p_next: (&raw const per_partition).cast(),
        encode_feedback_flags: feedback_flags,
    };
    let mut h264_profile = vk::VideoEncodeH264ProfileInfoKHR::default().std_profile_idc(77);
    h264_profile.p_next = (&raw const feedback).cast();
    let mut profile = vk::VideoProfileInfoKHR::default()
        .video_codec_operation(vk::VideoCodecOperationFlagsKHR::from_raw(0x0001_0000))
        .chroma_subsampling(vk::VideoChromaSubsamplingFlagsKHR::TYPE_420)
        .luma_bit_depth(vk::VideoComponentBitDepthFlagsKHR::TYPE_8)
        .chroma_bit_depth(vk::VideoComponentBitDepthFlagsKHR::TYPE_8);
    profile.p_next = (&raw const h264_profile).cast();
    let mut pool_create = vk::QueryPoolCreateInfo::default()
        .query_type(vk::QueryType::from_raw(QUERY_TYPE_VIDEO_ENCODE_FEEDBACK))
        .query_count(2);
    pool_create.p_next = (&raw const profile).cast();
    let pool = unsafe { device.create_query_pool(&pool_create, None) }
        .map_err(|error| format!("video encode feedback2 query pool: {error}"))?;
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
        device.destroy_query_pool(pool, None);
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
