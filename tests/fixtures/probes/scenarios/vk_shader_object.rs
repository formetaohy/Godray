use crate::support::{pump_messages, running};
use crate::vk_support::{
    Swapchain, Win32Context, create_device, create_standard_swapchain, has_extension, win32_context,
};

use ash::vk;
fn inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
    words.extend_from_slice(operands);
    words
}

fn pack_name(text: &str) -> Vec<u32> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect()
}

fn compute_shader() -> Vec<u32> {
    const TYPE_VOID: u32 = 19;
    const TYPE_INT: u32 = 21;
    const TYPE_FLOAT: u32 = 22;
    const TYPE_FUNCTION: u32 = 33;
    const CONSTANT: u32 = 43;
    const FUNCTION: u32 = 54;
    const FUNCTION_END: u32 = 56;
    const EXT_INST: u32 = 12;
    const EXT_INST_IMPORT: u32 = 11;
    const STRING: u32 = 7;
    const EXTENSION: u32 = 10;
    const ENTRY_POINT: u32 = 15;
    const EXECUTION_MODE: u32 = 16;
    const CAPABILITY: u32 = 17;
    const MEMORY_MODEL: u32 = 14;
    const IADD: u32 = 128;
    const IMUL: u32 = 132;
    const FADD: u32 = 129;
    const LABEL: u32 = 248;
    const RETURN: u32 = 253;

    let mut words = vec![0x0723_0203, 0x0001_0000, 0, 100, 0];
    words.extend(inst(CAPABILITY, &[1]));
    words.extend(inst(EXTENSION, &pack_name("SPV_KHR_non_semantic_info")));
    words.extend(inst(EXT_INST_IMPORT, &{
        let mut operands = vec![9];
        operands.extend(pack_name("NonSemantic.DebugPrintf"));
        operands
    }));
    words.extend(inst(MEMORY_MODEL, &[0, 1]));
    let mut entry = vec![5, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(ENTRY_POINT, &entry));
    words.extend(inst(EXECUTION_MODE, &[1, 17, 1, 1, 1]));
    let mut format = vec![10];
    format.extend(pack_name("value=%d f=%1.2f"));
    words.extend(inst(STRING, &format));
    words.extend(inst(TYPE_VOID, &[2]));
    words.extend(inst(TYPE_INT, &[3, 32, 0]));
    words.extend(inst(TYPE_FLOAT, &[4, 32]));
    words.extend(inst(TYPE_FUNCTION, &[5, 2]));
    words.extend(inst(CONSTANT, &[3, 6, 7]));
    words.extend(inst(CONSTANT, &[3, 7, 3]));
    words.extend(inst(CONSTANT, &[4, 8, 1.5f32.to_bits()]));
    words.extend(inst(FUNCTION, &[2, 1, 0, 5]));
    words.extend(inst(LABEL, &[14]));
    words.extend(inst(IADD, &[3, 11, 6, 7]));
    words.extend(inst(IMUL, &[3, 12, 11, 7]));
    words.extend(inst(FADD, &[4, 13, 8, 8]));
    words.extend(inst(EXT_INST, &[2, 15, 9, 1, 10, 12, 13]));
    words.extend(inst(RETURN, &[]));
    words.extend(inst(FUNCTION_END, &[]));
    words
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
        if !has_extension(instance, physical, ash::ext::shader_object::NAME)?
            || !has_extension(instance, physical, ash::khr::swapchain::NAME)?
        {
            continue;
        }
        let mut shader_object = vk::PhysicalDeviceShaderObjectFeaturesEXT::default();
        let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut shader_object);
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        if shader_object.shader_object != vk::TRUE {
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
                });
            }
        }
    }
    Err(
        "shader object unsupported: no physical device supports VK_EXT_shader_object with graphics, compute and present"
            .to_owned(),
    )
}

fn run() -> Result<(), String> {
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(c"godray-vk-shader-object-probe", vk::API_VERSION_1_3)?;
    let found = find_physical(&instance, &surface_instance, surface)?;
    let mut shader_features =
        vk::PhysicalDeviceShaderObjectFeaturesEXT::default().shader_object(true);
    let device_extensions = [
        ash::khr::swapchain::NAME.as_ptr(),
        ash::ext::shader_object::NAME.as_ptr(),
    ];
    let (device, queue) = create_device(
        &instance,
        found.physical,
        found.queue_family,
        vk::DeviceCreateInfo::default()
            .enabled_extension_names(&device_extensions)
            .push_next(&mut shader_features),
    )?;
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let shader_object_device = ash::ext::shader_object::Device::new(&instance, &device);
    let Swapchain {
        extent,
        handle: swapchain,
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
    let words = compute_shader();
    let code: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let create = vk::ShaderCreateInfoEXT::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .code_type(vk::ShaderCodeTypeEXT::SPIRV)
        .code(&code)
        .name(c"main");
    let shader = unsafe { shader_object_device.create_shaders(&[create], None) }
        .map_err(|(_, error)| format!("shader object unsupported: vkCreateShadersEXT: {error}"))?
        .into_iter()
        .next()
        .ok_or_else(|| "vkCreateShadersEXT returned no shader".to_owned())?;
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
            shader_object_device.cmd_bind_shaders(
                command,
                &[vk::ShaderStageFlags::COMPUTE],
                &[shader],
            );
            device.cmd_dispatch(command, 1, 1, 1);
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
        shader_object_device.destroy_shader(shader, None);
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
