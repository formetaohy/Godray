use crate::shader;
use crate::support::{pump_messages, running};
use crate::vk_support::{
    Win32Context, create_device, create_swapchain_image_views, find_memory_type, has_extension,
    win32_context,
};

use ash::vk;
const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;

#[repr(C)]
struct FeatureU32 {
    s_type: i32,
    p_next: *mut std::ffi::c_void,
    value: u32,
}

#[repr(C)]
struct PrimitiveTopologyListRestartFeature {
    s_type: i32,
    p_next: *mut std::ffi::c_void,
    list: u32,
    patch: u32,
}

#[derive(Clone, Copy)]
enum EarlyLate {
    Ext,
    Amd,
}

#[repr(C)]
struct PushConstantBankInfoRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    bank: u32,
}

#[repr(C)]
struct PushBankPropertiesRaw {
    s_type: i32,
    p_next: *mut std::ffi::c_void,
    max_graphics_push_constant_banks: u32,
    max_compute_push_constant_banks: u32,
    max_graphics_push_data_banks: u32,
    max_compute_push_data_banks: u32,
}

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
    early_late: Option<EarlyLate>,
    push_bank: bool,
}

fn feature_value(instance: &ash::Instance, physical: vk::PhysicalDevice, s_type: i32) -> bool {
    let mut raw = FeatureU32 {
        s_type,
        p_next: std::ptr::null_mut(),
        value: 0,
    };
    let mut features = vk::PhysicalDeviceFeatures2 {
        p_next: (&mut raw as *mut FeatureU32).cast(),
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(physical, &mut features) };
    raw.value != 0
}

fn words_to_bytes(words: Vec<u32>) -> Vec<u8> {
    words.into_iter().flat_map(u32::to_le_bytes).collect()
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    scenario: &str,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        if !has_extension(instance, physical, ash::ext::extended_dynamic_state3::NAME)?
            || !has_extension(instance, physical, ash::khr::swapchain::NAME)?
        {
            continue;
        }
        let mut push_bank = false;
        let early_late = if scenario == "early-late" {
            if has_extension(
                instance,
                physical,
                c"VK_EXT_shader_early_and_late_fragment_tests",
            )? && feature_value(instance, physical, 1_000_705_000)
            {
                Some(EarlyLate::Ext)
            } else if has_extension(
                instance,
                physical,
                c"VK_AMD_shader_early_and_late_fragment_tests",
            )? && feature_value(instance, physical, 1_000_321_000)
            {
                Some(EarlyLate::Amd)
            } else {
                continue;
            }
        } else if scenario == "restart-index" {
            if !has_extension(instance, physical, c"VK_EXT_primitive_restart_index")?
                || !feature_value(instance, physical, 1_000_678_000)
            {
                continue;
            }
            None
        } else if scenario == "modern" {
            if !has_extension(instance, physical, c"VK_EXT_frame_boundary")?
                || !has_extension(
                    instance,
                    physical,
                    c"VK_EXT_primitive_topology_list_restart",
                )?
                || !has_extension(instance, physical, c"VK_EXT_depth_clamp_zero_one")?
                || !feature_value(instance, physical, 1_000_375_000)
                || !feature_value(instance, physical, 1_000_356_000)
                || !feature_value(instance, physical, 1_000_421_000)
            {
                continue;
            }
            None
        } else if scenario == "push-bank" {
            if !has_extension(instance, physical, c"VK_NV_push_constant_bank")?
                || !has_extension(instance, physical, c"VK_KHR_maintenance6")?
                || !feature_value(instance, physical, 1_000_580_001)
                || !feature_value(instance, physical, 1_000_545_000)
            {
                continue;
            }
            let mut banks = PushBankPropertiesRaw {
                s_type: 1_000_580_002,
                p_next: std::ptr::null_mut(),
                max_graphics_push_constant_banks: 0,
                max_compute_push_constant_banks: 0,
                max_graphics_push_data_banks: 0,
                max_compute_push_data_banks: 0,
            };
            let mut properties = vk::PhysicalDeviceProperties2 {
                p_next: (&mut banks as *mut PushBankPropertiesRaw).cast(),
                ..Default::default()
            };
            unsafe {
                instance.get_physical_device_properties2(physical, &mut properties);
            }
            if banks.max_graphics_push_constant_banks < 2 {
                continue;
            }
            push_bank = true;
            None
        } else {
            None
        };
        let mut dynamic3 = vk::PhysicalDeviceExtendedDynamicState3FeaturesEXT::default();
        let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut dynamic3);
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        let base_features = unsafe { instance.get_physical_device_features(physical) };
        if base_features.fill_mode_non_solid != vk::TRUE {
            continue;
        }
        if scenario == "modern" && base_features.depth_clamp != vk::TRUE {
            continue;
        }
        if dynamic3.extended_dynamic_state3_color_blend_enable != vk::TRUE
            || dynamic3.extended_dynamic_state3_color_blend_equation != vk::TRUE
            || dynamic3.extended_dynamic_state3_color_write_mask != vk::TRUE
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
                    early_late,
                    push_bank,
                });
            }
        }
    }
    let scenario_suffix = match scenario {
        "early-late" => " early-and-late fragment tests",
        "restart-index" => " primitive restart index",
        "push-bank" => " push constant bank",
        "modern" => " modern rendering features",
        _ => "",
    };
    Err(format!(
        "state probe unsupported: no physical device exposes VK_EXT_extended_dynamic_state3 blend and write mask dynamic state, fillModeNonSolid and presentation{scenario_suffix}"
    ))
}

fn choose_depth_format(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Result<vk::Format, String> {
    for format in [
        vk::Format::D24_UNORM_S8_UINT,
        vk::Format::D32_SFLOAT_S8_UINT,
    ] {
        let properties =
            unsafe { instance.get_physical_device_format_properties(physical, format) };
        if properties
            .optimal_tiling_features
            .contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT)
        {
            return Ok(format);
        }
    }
    Err("state probe unsupported: no depth-stencil attachment format".to_owned())
}

fn create_depth_image(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    extent: vk::Extent2D,
    format: vk::Format,
) -> Result<(vk::Image, vk::DeviceMemory, vk::ImageView), String> {
    let create = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(format)
        .extent(vk::Extent3D {
            width: extent.width,
            height: extent.height,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let image = unsafe { device.create_image(&create, None) }
        .map_err(|error| format!("create depth image: {error}"))?;
    let requirements = unsafe { device.get_image_memory_requirements(image) };
    let memory_type = find_memory_type(
        instance,
        physical,
        &requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(memory_type),
            None,
        )
    }
    .map_err(|error| format!("allocate depth memory: {error}"))?;
    if let Err(error) = unsafe { device.bind_image_memory(image, memory, 0) } {
        return Err(format!("bind depth memory: {error}"));
    }
    let view_create = vk::ImageViewCreateInfo::default()
        .image(image)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(format)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });
    let view = unsafe { device.create_image_view(&view_create, None) }
        .map_err(|error| format!("create depth image view: {error}"))?;
    Ok((image, memory, view))
}

fn build_command(
    device: &ash::Device,
    dynamic3: &ash::ext::extended_dynamic_state3::Device,
    command: vk::CommandBuffer,
    render_pass: vk::RenderPass,
    framebuffer: vk::Framebuffer,
    pipeline: vk::Pipeline,
    extent: vk::Extent2D,
    restart_index: Option<(unsafe extern "system" fn(vk::CommandBuffer, u32), u32)>,
    push_bank: Option<(&ash::khr::maintenance6::Device, vk::PipelineLayout)>,
    index_buffer: Option<vk::Buffer>,
) -> Result<(), String> {
    let color_clear = vk::ClearValue {
        color: vk::ClearColorValue {
            float32: [0.1, 0.2, 0.3, 1.0],
        },
    };
    let depth_clear = vk::ClearValue {
        depth_stencil: vk::ClearDepthStencilValue {
            depth: 1.0,
            stencil: 0,
        },
    };
    let clears = [color_clear, depth_clear];
    let begin = vk::RenderPassBeginInfo::default()
        .render_pass(render_pass)
        .framebuffer(framebuffer)
        .render_area(vk::Rect2D {
            offset: vk::Offset2D { x: 0, y: 0 },
            extent,
        })
        .clear_values(&clears);
    let equation = vk::ColorBlendEquationEXT::default()
        .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .alpha_blend_op(vk::BlendOp::ADD);
    unsafe {
        device.cmd_begin_render_pass(command, &begin, vk::SubpassContents::INLINE);
        device.cmd_bind_pipeline(command, vk::PipelineBindPoint::GRAPHICS, pipeline);
        if let Some(index_buffer) = index_buffer {
            device.cmd_bind_index_buffer(command, index_buffer, 0, vk::IndexType::UINT16);
        }
        if let Some((set_restart, index)) = restart_index {
            set_restart(command, index);
        }
        if let Some((maintenance6, layout)) = push_bank {
            let push_values: [f32; 4] = [0.25, 0.5, 0.75, 1.0];
            let push_bytes = std::slice::from_raw_parts(
                push_values.as_ptr().cast::<u8>(),
                std::mem::size_of_val(&push_values),
            );
            let bank_info = PushConstantBankInfoRaw {
                s_type: 1_000_580_000,
                p_next: std::ptr::null(),
                bank: 1,
            };
            let mut push_info = vk::PushConstantsInfoKHR::default()
                .layout(layout)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                .offset(0)
                .values(push_bytes);
            push_info.p_next = (&bank_info as *const PushConstantBankInfoRaw).cast();
            maintenance6.cmd_push_constants2(command, &push_info);
        }
        device.cmd_set_front_face(command, vk::FrontFace::CLOCKWISE);
        device.cmd_set_depth_test_enable(command, true);
        device.cmd_set_depth_write_enable(command, true);
        device.cmd_set_depth_compare_op(command, vk::CompareOp::LESS);
        dynamic3.cmd_set_color_blend_enable(command, 0, &[vk::TRUE]);
        dynamic3.cmd_set_color_blend_equation(command, 0, &[equation]);
        dynamic3.cmd_set_color_write_mask(
            command,
            0,
            &[vk::ColorComponentFlags::R
                | vk::ColorComponentFlags::G
                | vk::ColorComponentFlags::B
                | vk::ColorComponentFlags::A],
        );
    }
    let draws: [(u32, u32, u32, vk::CullModeFlags); 6] = [
        (0, 0, 0, vk::CullModeFlags::NONE),
        (1, 0, 0, vk::CullModeFlags::NONE),
        (3, 32, 0, vk::CullModeFlags::BACK),
        (2, 32, 0, vk::CullModeFlags::BACK),
        (4, 0, 32, vk::CullModeFlags::NONE),
        (5, 32, 32, vk::CullModeFlags::NONE),
    ];
    for (instance, x, y, cull) in draws {
        let viewport = vk::Viewport::default()
            .x(x as f32)
            .y(y as f32)
            .width((extent.width / 2) as f32)
            .height((extent.height / 2) as f32)
            .min_depth(0.0)
            .max_depth(1.0);
        let scissor = vk::Rect2D::default()
            .offset(vk::Offset2D {
                x: x as i32,
                y: y as i32,
            })
            .extent(vk::Extent2D {
                width: extent.width / 2,
                height: extent.height / 2,
            });
        unsafe {
            device.cmd_set_viewport(command, 0, &[viewport]);
            device.cmd_set_scissor(command, 0, &[scissor]);
            device.cmd_set_cull_mode(command, cull);
            device.cmd_draw(command, 3, 1, 0, instance);
        }
    }
    if index_buffer.is_some() {
        unsafe {
            device.cmd_draw_indexed(command, 7, 1, 0, 0, 0);
        }
    }
    let bulk_draws = match std::env::var("GODRAY_PROBE_BULK_DRAWS") {
        Ok(value) => value
            .parse::<u32>()
            .map_err(|_| format!("bulk draw count {value:?} is not a number"))?,
        Err(_) => 0,
    };
    for _ in 0..bulk_draws {
        unsafe {
            device.cmd_draw(command, 3, 1, 0, 0);
        }
    }
    unsafe {
        device.cmd_end_render_pass(command);
    }
    Ok(())
}

fn create_scenario_image(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    format: vk::Format,
    extent: vk::Extent2D,
    samples: vk::SampleCountFlags,
    usage: vk::ImageUsageFlags,
    aspect: vk::ImageAspectFlags,
) -> Result<(vk::Image, vk::DeviceMemory, vk::ImageView), String> {
    let create = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(format)
        .extent(vk::Extent3D {
            width: extent.width,
            height: extent.height,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(samples)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let image = unsafe { device.create_image(&create, None) }
        .map_err(|error| format!("create scenario image: {error}"))?;
    let requirements = unsafe { device.get_image_memory_requirements(image) };
    let memory_type = find_memory_type(
        instance,
        physical,
        &requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(memory_type),
            None,
        )
    }
    .map_err(|error| format!("allocate scenario memory: {error}"))?;
    if let Err(error) = unsafe { device.bind_image_memory(image, memory, 0) } {
        return Err(format!("bind scenario memory: {error}"));
    }
    let view_create = vk::ImageViewCreateInfo::default()
        .image(image)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(format)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: aspect,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });
    let view = unsafe { device.create_image_view(&view_create, None) }
        .map_err(|error| format!("create scenario image view: {error}"))?;
    Ok((image, memory, view))
}

fn create_shader_module(device: &ash::Device, code: &[u8]) -> Result<vk::ShaderModule, String> {
    unsafe {
        device.create_shader_module(
            &vk::ShaderModuleCreateInfo::default().code(std::slice::from_raw_parts(
                code.as_ptr().cast::<u32>(),
                code.len() / 4,
            )),
            None,
        )
    }
    .map_err(|error| format!("scenario shader module: {error}"))
}

fn run_msaa_mrt(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    queue_family: u32,
    device: &ash::Device,
    queue: vk::Queue,
    swapchain_device: &ash::khr::swapchain::Device,
    swapchain: vk::SwapchainKHR,
    swapchain_images: &[vk::Image],
    swapchain_views: &[vk::ImageView],
    format: vk::Format,
    extent: vk::Extent2D,
    vertex_code: &[u8],
    mrt_fragment_code: &[u8],
) -> Result<(), String> {
    let (msaa_color0, msaa_color0_memory, msaa_color0_view) = create_scenario_image(
        instance,
        physical,
        device,
        format,
        extent,
        vk::SampleCountFlags::TYPE_4,
        vk::ImageUsageFlags::COLOR_ATTACHMENT,
        vk::ImageAspectFlags::COLOR,
    )?;
    let (msaa_color1, msaa_color1_memory, msaa_color1_view) = create_scenario_image(
        instance,
        physical,
        device,
        format,
        extent,
        vk::SampleCountFlags::TYPE_4,
        vk::ImageUsageFlags::COLOR_ATTACHMENT,
        vk::ImageAspectFlags::COLOR,
    )?;
    let (resolve1, resolve1_memory, resolve1_view) = create_scenario_image(
        instance,
        physical,
        device,
        format,
        extent,
        vk::SampleCountFlags::TYPE_1,
        vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
        vk::ImageAspectFlags::COLOR,
    )?;
    let (msaa_depth, msaa_depth_memory, msaa_depth_view) = create_scenario_image(
        instance,
        physical,
        device,
        vk::Format::D24_UNORM_S8_UINT,
        extent,
        vk::SampleCountFlags::TYPE_4,
        vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL,
    )?;
    let render_pass = {
        let color0 = vk::AttachmentDescription::default()
            .format(format)
            .samples(vk::SampleCountFlags::TYPE_4)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::DONT_CARE)
            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
        let color1 = color0;
        let swapchain_resolve = vk::AttachmentDescription::default()
            .format(format)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::DONT_CARE)
            .store_op(vk::AttachmentStoreOp::STORE)
            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .final_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL);
        let resolve1_attachment = vk::AttachmentDescription::default()
            .format(format)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::DONT_CARE)
            .store_op(vk::AttachmentStoreOp::STORE)
            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .final_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
        let depth = vk::AttachmentDescription::default()
            .format(vk::Format::D24_UNORM_S8_UINT)
            .samples(vk::SampleCountFlags::TYPE_4)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::DONT_CARE)
            .stencil_load_op(vk::AttachmentLoadOp::CLEAR)
            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .final_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
        let attachments = [
            color0,
            color1,
            swapchain_resolve,
            resolve1_attachment,
            depth,
        ];
        let color_references = [
            vk::AttachmentReference::default()
                .attachment(0)
                .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL),
            vk::AttachmentReference::default()
                .attachment(1)
                .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL),
        ];
        let resolve_references = [
            vk::AttachmentReference::default()
                .attachment(2)
                .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL),
            vk::AttachmentReference::default()
                .attachment(3)
                .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL),
        ];
        let depth_reference = vk::AttachmentReference::default()
            .attachment(4)
            .layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
        let subpass = vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&color_references)
            .resolve_attachments(&resolve_references)
            .depth_stencil_attachment(&depth_reference);
        unsafe {
            device
                .create_render_pass(
                    &vk::RenderPassCreateInfo::default()
                        .attachments(&attachments)
                        .subpasses(std::slice::from_ref(&subpass)),
                    None,
                )
                .map_err(|error| format!("msaa render pass: {error}"))?
        }
    };
    let mut framebuffers = Vec::with_capacity(swapchain_views.len());
    for view in swapchain_views {
        let attachments = [
            msaa_color0_view,
            msaa_color1_view,
            *view,
            resolve1_view,
            msaa_depth_view,
        ];
        framebuffers.push(
            unsafe {
                device.create_framebuffer(
                    &vk::FramebufferCreateInfo::default()
                        .render_pass(render_pass)
                        .attachments(&attachments)
                        .width(extent.width)
                        .height(extent.height)
                        .layers(1),
                    None,
                )
            }
            .map_err(|error| format!("msaa framebuffer: {error}"))?,
        );
    }
    let vertex_module = create_shader_module(device, vertex_code)?;
    let fragment_module = create_shader_module(device, mrt_fragment_code)?;
    let pipeline_layout =
        unsafe { device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default(), None) }
            .map_err(|error| format!("scenario pipeline layout: {error}"))?;
    let dummy_viewport = vk::Viewport::default()
        .width(extent.width as f32)
        .height(extent.height as f32)
        .min_depth(0.0)
        .max_depth(1.0);
    let dummy_scissor = vk::Rect2D::default().extent(extent);
    let viewport_state = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1)
        .viewports(std::slice::from_ref(&dummy_viewport))
        .scissors(std::slice::from_ref(&dummy_scissor));
    let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST)
        .primitive_restart_enable(false);
    let rasterization = vk::PipelineRasterizationStateCreateInfo::default()
        .depth_clamp_enable(false)
        .rasterizer_discard_enable(false)
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .front_face(vk::FrontFace::CLOCKWISE)
        .depth_bias_enable(false)
        .line_width(1.0);
    let blend_attachment = vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(true)
        .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .alpha_blend_op(vk::BlendOp::ADD)
        .color_write_mask(
            vk::ColorComponentFlags::R
                | vk::ColorComponentFlags::G
                | vk::ColorComponentFlags::B
                | vk::ColorComponentFlags::A,
        );
    let default_stencil = vk::StencilOpState::default()
        .fail_op(vk::StencilOp::KEEP)
        .pass_op(vk::StencilOp::KEEP)
        .depth_fail_op(vk::StencilOp::KEEP)
        .compare_op(vk::CompareOp::ALWAYS)
        .compare_mask(0xff)
        .write_mask(0xff)
        .reference(0);
    let depth_stencil = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(true)
        .depth_write_enable(true)
        .depth_compare_op(vk::CompareOp::LESS)
        .depth_bounds_test_enable(false)
        .stencil_test_enable(false)
        .front(default_stencil)
        .back(default_stencil);
    let sample_mask = u32::MAX;
    let pipeline = {
        let stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(vertex_module)
                .name(c"main"),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(fragment_module)
                .name(c"main"),
        ];
        let multisample = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_4)
            .sample_shading_enable(false)
            .alpha_to_coverage_enable(false)
            .sample_mask(std::slice::from_ref(&sample_mask));
        let blend_attachments = [blend_attachment, blend_attachment];
        let blend = vk::PipelineColorBlendStateCreateInfo::default()
            .logic_op_enable(false)
            .attachments(&blend_attachments);
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
        let create = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex_input)
            .input_assembly_state(&input_assembly)
            .viewport_state(&viewport_state)
            .rasterization_state(&rasterization)
            .multisample_state(&multisample)
            .depth_stencil_state(&depth_stencil)
            .color_blend_state(&blend)
            .layout(pipeline_layout)
            .render_pass(render_pass)
            .subpass(0);
        unsafe {
            device
                .create_graphics_pipelines(
                    vk::PipelineCache::null(),
                    std::slice::from_ref(&create),
                    None,
                )
                .map_err(|(_, error)| format!("msaa pipeline: {error}"))?
                .into_iter()
                .next()
                .ok_or_else(|| "msaa pipeline missing".to_owned())?
        }
    };
    unsafe {
        device.destroy_shader_module(vertex_module, None);
        device.destroy_shader_module(fragment_module, None);
    }
    let pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(queue_family)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
            None,
        )
    }
    .map_err(|error| format!("scenario command pool: {error}"))?;
    let command = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("scenario command buffer: {error}"))?[0];
    let acquire = unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
        .map_err(|error| format!("scenario acquire semaphore: {error}"))?;
    let rendered = unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
        .map_err(|error| format!("scenario render semaphore: {error}"))?;
    let color_range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
        pump_messages();
        let (image_index, _) = unsafe {
            swapchain_device.acquire_next_image(swapchain, u64::MAX, acquire, vk::Fence::null())
        }
        .map_err(|error| format!("scenario acquire: {error}"))?;
        unsafe {
            device
                .reset_command_pool(pool, vk::CommandPoolResetFlags::empty())
                .map_err(|error| format!("scenario reset pool: {error}"))?;
            device
                .begin_command_buffer(
                    command,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("scenario begin command: {error}"))?;
            let color_clear = vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.1, 0.2, 0.3, 1.0],
                },
            };
            let depth_clear = vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: 1.0,
                    stencil: 0,
                },
            };
            let clears = [
                color_clear,
                color_clear,
                color_clear,
                color_clear,
                depth_clear,
            ];
            let begin = vk::RenderPassBeginInfo::default()
                .render_pass(render_pass)
                .framebuffer(framebuffers[image_index as usize])
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent,
                })
                .clear_values(&clears);
            device.cmd_begin_render_pass(command, &begin, vk::SubpassContents::INLINE);
            device.cmd_bind_pipeline(command, vk::PipelineBindPoint::GRAPHICS, pipeline);
            device.cmd_draw(command, 3, 1, 0, 4);
            device.cmd_end_render_pass(command);
            let swapchain_barrier = vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(swapchain_images[image_index as usize])
                .subresource_range(color_range);
            let resolve1_barrier = vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
                .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(resolve1)
                .subresource_range(color_range);
            let barriers = [swapchain_barrier, resolve1_barrier];
            device.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &barriers,
            );
            let copy_region = vk::ImageCopy::default()
                .src_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .src_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
                .dst_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .dst_offset(vk::Offset3D {
                    x: (WIDTH / 2) as i32,
                    y: 0,
                    z: 0,
                })
                .extent(vk::Extent3D {
                    width: WIDTH / 2,
                    height: HEIGHT,
                    depth: 1,
                });
            device.cmd_copy_image(
                command,
                resolve1,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                swapchain_images[image_index as usize],
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[copy_region],
            );
            let present_barrier = vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::empty())
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(swapchain_images[image_index as usize])
                .subresource_range(color_range);
            device.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[present_barrier],
            );
            device
                .end_command_buffer(command)
                .map_err(|error| format!("scenario end command: {error}"))?;
            let wait = [acquire];
            let wait_stages =
                [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
                    | vk::PipelineStageFlags::TRANSFER];
            let signal = [rendered];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(&wait)
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(std::slice::from_ref(&command))
                .signal_semaphores(&signal);
            device
                .queue_submit(queue, &[submit], vk::Fence::null())
                .map_err(|error| format!("scenario queue submit: {error}"))?;
            let present = vk::PresentInfoKHR::default()
                .wait_semaphores(&signal)
                .swapchains(std::slice::from_ref(&swapchain))
                .image_indices(std::slice::from_ref(&image_index));
            match swapchain_device.queue_present(queue, &present) {
                Ok(_) | Err(vk::Result::SUBOPTIMAL_KHR) => {}
                Err(error) => return Err(format!("scenario present: {error}")),
            }
            device
                .queue_wait_idle(queue)
                .map_err(|error| format!("scenario queue idle: {error}"))?;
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
        device.destroy_command_pool(pool, None);
        device.destroy_pipeline(pipeline, None);
        device.destroy_pipeline_layout(pipeline_layout, None);
        for framebuffer in framebuffers {
            device.destroy_framebuffer(framebuffer, None);
        }
        device.destroy_render_pass(render_pass, None);
        device.destroy_image_view(msaa_color0_view, None);
        device.destroy_image(msaa_color0, None);
        device.free_memory(msaa_color0_memory, None);
        device.destroy_image_view(msaa_color1_view, None);
        device.destroy_image(msaa_color1, None);
        device.free_memory(msaa_color1_memory, None);
        device.destroy_image_view(resolve1_view, None);
        device.destroy_image(resolve1, None);
        device.free_memory(resolve1_memory, None);
        device.destroy_image_view(msaa_depth_view, None);
        device.destroy_image(msaa_depth, None);
        device.free_memory(msaa_depth_memory, None);
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let scenario = std::env::var("GODRAY_PROBE_SCENARIO").unwrap_or_default();
    let vertex_code = shader::bytecode("vk_state_vert")?;
    let mrt_fragment_code = if scenario == "msaa-mrt" {
        Some(shader::bytecode("vk_state_mrt_frag")?)
    } else {
        None
    };
    let Win32Context {
        window: _window,
        entry: _entry,
        instance,
        surface_instance,
        surface,
    } = win32_context(c"godray-vk-state-probe", vk::API_VERSION_1_3)?;
    let found = find_physical(&instance, &surface_instance, surface, &scenario)?;
    let fragment_code = match found.early_late {
        Some(EarlyLate::Ext) => words_to_bytes(crate::vk_raw::spirv_early_late(true)),
        Some(EarlyLate::Amd) => words_to_bytes(crate::vk_raw::spirv_early_late(false)),
        None if found.push_bank => words_to_bytes(crate::vk_raw::spirv_push_bank_fragment()),
        None => shader::bytecode("vk_state_frag")?,
    };
    let formats =
        unsafe { surface_instance.get_physical_device_surface_formats(found.physical, surface) }
            .map_err(|error| format!("surface formats: {error}"))?;
    let format = formats
        .iter()
        .copied()
        .find(|format| {
            format.format == vk::Format::R8G8B8A8_UNORM
                && format.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
        })
        .ok_or_else(|| {
            "state probe unsupported: surface does not expose R8G8B8A8_UNORM nonlinear".to_owned()
        })?;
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
            width: WIDTH,
            height: HEIGHT,
        }
    };
    if extent.width != WIDTH || extent.height != HEIGHT {
        return Err(format!(
            "state probe unsupported: surface extent {}x{} is not {WIDTH}x{HEIGHT}",
            extent.width, extent.height
        ));
    }
    let mut dynamic3 = vk::PhysicalDeviceExtendedDynamicState3FeaturesEXT {
        extended_dynamic_state3_color_blend_enable: vk::TRUE,
        extended_dynamic_state3_color_blend_equation: vk::TRUE,
        extended_dynamic_state3_color_write_mask: vk::TRUE,
        ..Default::default()
    };
    let features = vk::PhysicalDeviceFeatures::default()
        .fill_mode_non_solid(true)
        .independent_blend(true)
        .depth_clamp(scenario == "modern");
    let mut device_extensions: Vec<*const std::ffi::c_char> = vec![
        ash::khr::swapchain::NAME.as_ptr(),
        ash::ext::extended_dynamic_state3::NAME.as_ptr(),
    ];
    let mut raw_feature = FeatureU32 {
        s_type: 0,
        p_next: std::ptr::null_mut(),
        value: 1,
    };
    let mut raw_feature_enabled = false;
    let mut maintenance6_feature = FeatureU32 {
        s_type: 1_000_545_000,
        p_next: std::ptr::null_mut(),
        value: 1,
    };
    let mut push_bank_feature = FeatureU32 {
        s_type: 1_000_580_001,
        p_next: std::ptr::null_mut(),
        value: 1,
    };
    let mut frame_boundary_feature = FeatureU32 {
        s_type: 1_000_375_000,
        p_next: std::ptr::null_mut(),
        value: 1,
    };
    let mut list_restart_feature = PrimitiveTopologyListRestartFeature {
        s_type: 1_000_356_000,
        p_next: std::ptr::null_mut(),
        list: 1,
        patch: 0,
    };
    let mut depth_clamp_feature = FeatureU32 {
        s_type: 1_000_421_000,
        p_next: std::ptr::null_mut(),
        value: 1,
    };
    match found.early_late {
        Some(EarlyLate::Ext) => {
            device_extensions.push(c"VK_EXT_shader_early_and_late_fragment_tests".as_ptr());
            raw_feature.s_type = 1_000_705_000;
            raw_feature_enabled = true;
        }
        Some(EarlyLate::Amd) => {
            device_extensions.push(c"VK_AMD_shader_early_and_late_fragment_tests".as_ptr());
            raw_feature.s_type = 1_000_321_000;
            raw_feature_enabled = true;
        }
        None => {}
    }
    if scenario == "restart-index" {
        device_extensions.push(c"VK_EXT_primitive_restart_index".as_ptr());
        raw_feature.s_type = 1_000_678_000;
        raw_feature_enabled = true;
    }
    if scenario == "modern" {
        device_extensions.push(c"VK_EXT_frame_boundary".as_ptr());
        device_extensions.push(c"VK_EXT_primitive_topology_list_restart".as_ptr());
        device_extensions.push(c"VK_EXT_depth_clamp_zero_one".as_ptr());
    }
    if found.push_bank {
        device_extensions.push(c"VK_KHR_maintenance6".as_ptr());
        device_extensions.push(c"VK_NV_push_constant_bank".as_ptr());
    }
    let mut device_create = vk::DeviceCreateInfo::default()
        .enabled_extension_names(&device_extensions)
        .enabled_features(&features);
    let dynamic3_pointer = std::ptr::from_mut(&mut dynamic3).cast::<std::ffi::c_void>();
    let mut feature_head = dynamic3_pointer as *const std::ffi::c_void;
    if found.push_bank {
        maintenance6_feature.p_next = feature_head as *mut std::ffi::c_void;
        feature_head = (&maintenance6_feature as *const FeatureU32).cast();
        push_bank_feature.p_next = feature_head as *mut std::ffi::c_void;
        feature_head = (&push_bank_feature as *const FeatureU32).cast();
    }
    if scenario == "modern" {
        depth_clamp_feature.p_next = feature_head as *mut std::ffi::c_void;
        feature_head = (&depth_clamp_feature as *const FeatureU32).cast();
        list_restart_feature.p_next = feature_head as *mut std::ffi::c_void;
        feature_head = (&list_restart_feature as *const PrimitiveTopologyListRestartFeature).cast();
        frame_boundary_feature.p_next = feature_head as *mut std::ffi::c_void;
        feature_head = (&frame_boundary_feature as *const FeatureU32).cast();
    }
    if raw_feature_enabled {
        raw_feature.p_next = feature_head as *mut std::ffi::c_void;
        feature_head = (&raw_feature as *const FeatureU32).cast();
    }
    device_create.p_next = feature_head;
    let (device, queue) =
        create_device(&instance, found.physical, found.queue_family, device_create)?;
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let dynamic3 = ash::ext::extended_dynamic_state3::Device::new(&instance, &device);
    let push_bank = if found.push_bank {
        Some(ash::khr::maintenance6::Device::new(&instance, &device))
    } else {
        None
    };
    let restart_index = if scenario == "restart-index" {
        let pointer = unsafe {
            instance.get_device_proc_addr(
                device.handle(),
                c"vkCmdSetPrimitiveRestartIndexEXT".as_ptr(),
            )
        }
        .ok_or_else(|| {
            "state probe unsupported: vkCmdSetPrimitiveRestartIndexEXT is unavailable".to_owned()
        })?;
        Some((
            unsafe {
                std::mem::transmute::<
                    unsafe extern "system" fn(),
                    unsafe extern "system" fn(vk::CommandBuffer, u32),
                >(pointer)
            },
            0x1234_5678,
        ))
    } else {
        None
    };

    let swapchain_create = vk::SwapchainCreateInfoKHR::default()
        .surface(surface)
        .min_image_count(2)
        .image_format(format.format)
        .image_color_space(format.color_space)
        .image_extent(extent)
        .image_array_layers(1)
        .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_DST)
        .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
        .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
        .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
        .present_mode(vk::PresentModeKHR::FIFO)
        .clipped(true);
    let swapchain = unsafe { swapchain_device.create_swapchain(&swapchain_create, None) }
        .map_err(|error| format!("vkCreateSwapchainKHR: {error}"))?;
    let swapchain_images = unsafe { swapchain_device.get_swapchain_images(swapchain) }
        .map_err(|error| format!("swapchain images: {error}"))?;
    let views = create_swapchain_image_views(&device, &swapchain_images, format.format)?;
    if let Some(mrt_fragment_code) = mrt_fragment_code.as_deref() {
        return run_msaa_mrt(
            &instance,
            found.physical,
            found.queue_family,
            &device,
            queue,
            &swapchain_device,
            swapchain,
            &swapchain_images,
            &views,
            format.format,
            extent,
            &vertex_code,
            mrt_fragment_code,
        );
    }
    let depth_format = choose_depth_format(&instance, found.physical)?;
    let (depth_image, depth_memory, depth_view) =
        create_depth_image(&instance, found.physical, &device, extent, depth_format)?;

    let color_attachment = vk::AttachmentDescription::default()
        .format(format.format)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::STORE)
        .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
        .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .final_layout(vk::ImageLayout::PRESENT_SRC_KHR);
    let depth_attachment = vk::AttachmentDescription::default()
        .format(depth_format)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::STORE)
        .stencil_load_op(vk::AttachmentLoadOp::CLEAR)
        .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .final_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
    let attachments = [color_attachment, depth_attachment];
    let color_reference = vk::AttachmentReference::default()
        .attachment(0)
        .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
    let depth_reference = vk::AttachmentReference::default()
        .attachment(1)
        .layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
    let subpass = vk::SubpassDescription::default()
        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
        .color_attachments(std::slice::from_ref(&color_reference))
        .depth_stencil_attachment(&depth_reference);
    let render_pass_create = vk::RenderPassCreateInfo::default()
        .attachments(&attachments)
        .subpasses(std::slice::from_ref(&subpass));
    let render_pass = unsafe { device.create_render_pass(&render_pass_create, None) }
        .map_err(|error| format!("render pass: {error}"))?;
    let mut framebuffers = Vec::new();
    for view in &views {
        let framebuffer_attachments = [*view, depth_view];
        let framebuffer_create = vk::FramebufferCreateInfo::default()
            .render_pass(render_pass)
            .attachments(&framebuffer_attachments)
            .width(extent.width)
            .height(extent.height)
            .layers(1);
        framebuffers.push(
            unsafe { device.create_framebuffer(&framebuffer_create, None) }
                .map_err(|error| format!("framebuffer: {error}"))?,
        );
    }

    let vertex_module = unsafe {
        device.create_shader_module(
            &vk::ShaderModuleCreateInfo::default().code(std::slice::from_raw_parts(
                vertex_code.as_ptr().cast::<u32>(),
                vertex_code.len() / 4,
            )),
            None,
        )
    }
    .map_err(|error| format!("vertex module: {error}"))?;
    let fragment_module = unsafe {
        device.create_shader_module(
            &vk::ShaderModuleCreateInfo::default().code(std::slice::from_raw_parts(
                fragment_code.as_ptr().cast::<u32>(),
                fragment_code.len() / 4,
            )),
            None,
        )
    }
    .map_err(|error| format!("fragment module: {error}"))?;
    let stages = [
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vertex_module)
            .name(c"main"),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(fragment_module)
            .name(c"main"),
    ];
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST)
        .primitive_restart_enable(scenario == "modern");
    let dummy_viewport = vk::Viewport::default()
        .width(WIDTH as f32)
        .height(HEIGHT as f32)
        .min_depth(0.0)
        .max_depth(1.0);
    let dummy_scissor = vk::Rect2D::default().extent(vk::Extent2D {
        width: WIDTH,
        height: HEIGHT,
    });
    let viewport_state = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1)
        .viewports(std::slice::from_ref(&dummy_viewport))
        .scissors(std::slice::from_ref(&dummy_scissor));
    let rasterization = vk::PipelineRasterizationStateCreateInfo::default()
        .depth_clamp_enable(scenario == "modern")
        .rasterizer_discard_enable(false)
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::BACK)
        .front_face(vk::FrontFace::CLOCKWISE)
        .depth_bias_enable(false)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1)
        .sample_shading_enable(false);
    let default_stencil = vk::StencilOpState::default()
        .fail_op(vk::StencilOp::KEEP)
        .pass_op(vk::StencilOp::KEEP)
        .depth_fail_op(vk::StencilOp::KEEP)
        .compare_op(vk::CompareOp::ALWAYS)
        .compare_mask(0xff)
        .write_mask(0xff)
        .reference(0);
    let depth_stencil = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(true)
        .depth_write_enable(true)
        .depth_compare_op(vk::CompareOp::LESS)
        .depth_bounds_test_enable(false)
        .stencil_test_enable(false)
        .front(default_stencil)
        .back(default_stencil);
    let blend_attachment = vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(true)
        .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .alpha_blend_op(vk::BlendOp::ADD)
        .color_write_mask(
            vk::ColorComponentFlags::R
                | vk::ColorComponentFlags::G
                | vk::ColorComponentFlags::B
                | vk::ColorComponentFlags::A,
        );
    let blend = vk::PipelineColorBlendStateCreateInfo::default()
        .logic_op_enable(false)
        .attachments(std::slice::from_ref(&blend_attachment));
    let dynamic_states = [
        vk::DynamicState::VIEWPORT,
        vk::DynamicState::SCISSOR,
        vk::DynamicState::CULL_MODE,
        vk::DynamicState::FRONT_FACE,
        vk::DynamicState::DEPTH_TEST_ENABLE,
        vk::DynamicState::DEPTH_WRITE_ENABLE,
        vk::DynamicState::DEPTH_COMPARE_OP,
        vk::DynamicState::COLOR_BLEND_ENABLE_EXT,
        vk::DynamicState::COLOR_BLEND_EQUATION_EXT,
        vk::DynamicState::COLOR_WRITE_MASK_EXT,
    ];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let push_constant_ranges = [vk::PushConstantRange::default()
        .stage_flags(vk::ShaderStageFlags::FRAGMENT)
        .offset(0)
        .size(16)];
    let pipeline_layout = unsafe {
        device.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo::default().push_constant_ranges(if found.push_bank {
                &push_constant_ranges[..]
            } else {
                &[]
            }),
            None,
        )
    }
    .map_err(|error| format!("pipeline layout: {error}"))?;
    let pipeline_create = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&input_assembly)
        .viewport_state(&viewport_state)
        .rasterization_state(&rasterization)
        .multisample_state(&multisample)
        .depth_stencil_state(&depth_stencil)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(pipeline_layout)
        .render_pass(render_pass)
        .subpass(0);
    let pipeline = unsafe {
        device.create_graphics_pipelines(
            vk::PipelineCache::null(),
            std::slice::from_ref(&pipeline_create),
            None,
        )
    }
    .map_err(|(_, error)| format!("graphics pipeline: {error}"))?
    .into_iter()
    .next()
    .ok_or_else(|| "graphics pipeline missing".to_owned())?;
    unsafe {
        device.destroy_shader_module(vertex_module, None);
        device.destroy_shader_module(fragment_module, None);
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
    let command = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("command buffers: {error}"))?[0];
    let acquire = unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
        .map_err(|error| format!("acquire semaphore: {error}"))?;
    let rendered = unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
        .map_err(|error| format!("render semaphore: {error}"))?;
    let (index_buffer, index_memory) = if scenario == "modern" {
        let indices: [u16; 7] = [0, 1, 2, u16::MAX, 2, 1, 0];
        let create = vk::BufferCreateInfo::default()
            .size(std::mem::size_of_val(&indices) as u64)
            .usage(vk::BufferUsageFlags::INDEX_BUFFER)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let buffer = unsafe { device.create_buffer(&create, None) }
            .map_err(|error| format!("index buffer: {error}"))?;
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        let memory_type = find_memory_type(
            &instance,
            found.physical,
            &requirements,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        let memory = unsafe {
            device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(memory_type),
                None,
            )
        }
        .map_err(|error| format!("index memory: {error}"))?;
        unsafe { device.bind_buffer_memory(buffer, memory, 0) }
            .map_err(|error| format!("bind index memory: {error}"))?;
        let mapped =
            unsafe { device.map_memory(memory, 0, requirements.size, vk::MemoryMapFlags::empty()) }
                .map_err(|error| format!("map index memory: {error}"))?;
        unsafe {
            std::ptr::copy_nonoverlapping(
                indices.as_ptr().cast::<u8>(),
                mapped.cast::<u8>(),
                std::mem::size_of_val(&indices),
            );
            device.unmap_memory(memory);
        }
        (Some(buffer), Some(memory))
    } else {
        (None, None)
    };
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
                .map_err(|error| format!("begin command: {error}"))?;
            build_command(
                &device,
                &dynamic3,
                command,
                render_pass,
                framebuffers[image_index as usize],
                pipeline,
                extent,
                restart_index,
                push_bank.as_ref().map(|device| (device, pipeline_layout)),
                index_buffer,
            )?;
            device
                .end_command_buffer(command)
                .map_err(|error| format!("end command: {error}"))?;
            let wait = [acquire];
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let signal = [rendered];
            let boundary_image = swapchain_images[image_index as usize];
            let mut frame_boundary = (scenario == "modern").then(|| {
                vk::FrameBoundaryEXT::default()
                    .flags(vk::FrameBoundaryFlagsEXT::FRAME_END)
                    .frame_id(0x1234)
                    .images(std::slice::from_ref(&boundary_image))
                    .tag_name(0x5678)
                    .tag(b"godray-frame-boundary")
            });
            let mut submit = vk::SubmitInfo::default()
                .wait_semaphores(&wait)
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(std::slice::from_ref(&command))
                .signal_semaphores(&signal);
            if let Some(boundary) = frame_boundary.as_mut() {
                submit = submit.push_next(boundary);
            }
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
        if let Some(buffer) = index_buffer {
            device.destroy_buffer(buffer, None);
        }
        if let Some(memory) = index_memory {
            device.free_memory(memory, None);
        }
        device.destroy_semaphore(acquire, None);
        device.destroy_semaphore(rendered, None);
        device.destroy_command_pool(pool, None);
        device.destroy_pipeline(pipeline, None);
        device.destroy_pipeline_layout(pipeline_layout, None);
        for framebuffer in framebuffers {
            device.destroy_framebuffer(framebuffer, None);
        }
        device.destroy_render_pass(render_pass, None);
        device.destroy_image_view(depth_view, None);
        device.destroy_image(depth_image, None);
        device.free_memory(depth_memory, None);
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
