use crate::support::{Window, pump_messages, running};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

use ash::vk;
const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const INDEX_BUFFER_SIZE: u64 = 64;
const ACCESS3_STRUCTURE_TYPE: i32 = 1_000_574_002;
const RESOLVE_MODE_STRUCTURE_TYPE: i32 = 1_000_630_004;
const MAINTENANCE_7_STRUCTURE_TYPE: i32 = 1_000_562_000;
const MAINTENANCE_8_STRUCTURE_TYPE: i32 = 1_000_574_000;
const MAINTENANCE_9_STRUCTURE_TYPE: i32 = 1_000_584_000;
const MAINTENANCE_10_STRUCTURE_TYPE: i32 = 1_000_630_000;
const MAINTENANCE_11_STRUCTURE_TYPE: i32 = 1_000_657_000;
const MAINTENANCE_12_STRUCTURE_TYPE: i32 = 1_000_680_000;
const DEPENDENCY_QUEUE_FAMILY_OWNERSHIP_ALL_STAGES: u32 = 0x20;
const DEPENDENCY_ASYMMETRIC_EVENT: u32 = 0x40;

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
    second_family: Option<u32>,
    maintenance12_extension: bool,
}

#[repr(C)]
pub(crate) struct Feature {
    s_type: i32,
    p_next: *mut std::ffi::c_void,
    enabled: u32,
}

impl Feature {
    fn new(s_type: i32) -> Self {
        Self {
            s_type,
            p_next: std::ptr::null_mut(),
            enabled: 0,
        }
    }

    fn link(&mut self, tail: *mut std::ffi::c_void) -> *mut std::ffi::c_void {
        self.p_next = tail;
        (self as *mut Self).cast()
    }
}

#[repr(C)]
struct MemoryBarrierAccessFlags3 {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    source_access_3: u64,
    destination_access_3: u64,
}

#[repr(C)]
struct ResolveImageModeInfo {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    flags: u32,
    resolve_mode: u32,
    stencil_resolve_mode: u32,
}

fn supports_extension(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    name: &std::ffi::CStr,
) -> bool {
    unsafe { instance.enumerate_device_extension_properties(physical) }
        .map(|extensions| {
            extensions
                .iter()
                .any(|extension| extension.extension_name_as_c_str() == Ok(name))
        })
        .unwrap_or(false)
}

fn find_physical(
    instance: &ash::Instance,
    surface_instance: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    let required = [
        c"VK_KHR_maintenance7",
        c"VK_KHR_maintenance8",
        c"VK_KHR_maintenance9",
        c"VK_KHR_maintenance10",
        c"VK_KHR_maintenance11",
    ];
    for physical in physicals {
        if !required
            .iter()
            .all(|name| supports_extension(instance, physical, name))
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
            if family.queue_count == 0
                || !family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                || !present
            {
                continue;
            }
            let second_family = families
                .iter()
                .enumerate()
                .filter(|(other, properties)| {
                    *other as u32 != index as u32
                        && properties.queue_count >= 1
                        && properties.queue_flags.intersects(
                            vk::QueueFlags::TRANSFER
                                | vk::QueueFlags::COMPUTE
                                | vk::QueueFlags::GRAPHICS,
                        )
                })
                .min_by_key(|(_, properties)| {
                    if properties.queue_flags.contains(vk::QueueFlags::TRANSFER)
                        && !properties.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                    {
                        0
                    } else if properties.queue_flags.contains(vk::QueueFlags::COMPUTE)
                        && !properties.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                    {
                        1
                    } else {
                        2
                    }
                })
                .map(|(other, _)| other as u32);
            return Ok(Found {
                physical,
                queue_family: index as u32,
                second_family,
                maintenance12_extension: supports_extension(
                    instance,
                    physical,
                    c"VK_KHR_maintenance12",
                ),
            });
        }
    }
    Err("maintenance unsupported: no physical device exposes graphics presentation with maintenance7-11".to_owned())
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
        .ok_or_else(|| {
            format!(
                "maintenance unsupported: no memory type for flags {:#x}",
                flags.as_raw()
            )
        })
}

fn create_buffer(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    size: u64,
    usage: vk::BufferUsageFlags,
    flags: vk::MemoryPropertyFlags,
) -> Result<(vk::Buffer, vk::DeviceMemory), String> {
    let buffer = unsafe {
        device
            .create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(size)
                    .usage(usage)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )
            .map_err(|error| format!("maintenance unsupported: buffer: {error}"))?
    };
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    let memory_type = find_memory_type(instance, physical, &requirements, flags)?;
    let memory = unsafe {
        device
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(memory_type),
                None,
            )
            .map_err(|error| format!("maintenance unsupported: buffer memory: {error}"))?
    };
    unsafe { device.bind_buffer_memory(buffer, memory, 0) }
        .map_err(|error| format!("maintenance unsupported: bind buffer: {error}"))?;
    Ok((buffer, memory))
}

fn create_image(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    create: vk::ImageCreateInfo<'_>,
) -> Result<(vk::Image, vk::DeviceMemory), String> {
    let image = unsafe { device.create_image(&create, None) }
        .map_err(|error| format!("maintenance unsupported: image: {error}"))?;
    let requirements = unsafe { device.get_image_memory_requirements(image) };
    let memory_type = find_memory_type(
        instance,
        physical,
        &requirements,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let memory = unsafe {
        device
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(memory_type),
                None,
            )
            .map_err(|error| format!("maintenance unsupported: image memory: {error}"))?
    };
    unsafe { device.bind_image_memory(image, memory, 0) }
        .map_err(|error| format!("maintenance unsupported: bind image: {error}"))?;
    Ok((image, memory))
}

fn create_2d_image(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
    format: vk::Format,
    samples: vk::SampleCountFlags,
    usage: vk::ImageUsageFlags,
) -> Result<(vk::Image, vk::DeviceMemory), String> {
    create_image(
        instance,
        physical,
        device,
        vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width: 4,
                height: 4,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(samples)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED),
    )
}

fn zero_access3() -> MemoryBarrierAccessFlags3 {
    MemoryBarrierAccessFlags3 {
        s_type: ACCESS3_STRUCTURE_TYPE,
        p_next: std::ptr::null(),
        source_access_3: 0,
        destination_access_3: 0,
    }
}

fn memory_barrier(
    stage: vk::PipelineStageFlags2,
    access: vk::AccessFlags2,
) -> vk::MemoryBarrier2<'static> {
    vk::MemoryBarrier2::default()
        .src_stage_mask(stage)
        .dst_stage_mask(stage)
        .src_access_mask(access)
        .dst_access_mask(access)
}

fn image_barrier(
    image: vk::Image,
    aspect: vk::ImageAspectFlags,
    old_layout: vk::ImageLayout,
    new_layout: vk::ImageLayout,
    source_family: u32,
    destination_family: u32,
) -> vk::ImageMemoryBarrier2<'static> {
    vk::ImageMemoryBarrier2::default()
        .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
        .dst_stage_mask(vk::PipelineStageFlags2::TRANSFER)
        .old_layout(old_layout)
        .new_layout(new_layout)
        .src_queue_family_index(source_family)
        .dst_queue_family_index(destination_family)
        .image(image)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: aspect,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        })
}

struct PushConstantResources {
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    descriptor_set: vk::DescriptorSet,
}

fn create_push_constant_resources(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    device: &ash::Device,
) -> Result<PushConstantResources, String> {
    let words = crate::spirv::spirv("vk_maintenance_push")
        .map_err(|error| format!("maintenance unsupported: push constant shader: {error}"))?;
    let shader = unsafe {
        device
            .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None)
            .map_err(|error| {
                format!("maintenance unsupported: push constant shader module: {error}")
            })?
    };
    let descriptor_layout = unsafe {
        device
            .create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&[
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(0)
                        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                        .descriptor_count(1)
                        .stage_flags(vk::ShaderStageFlags::COMPUTE),
                ]),
                None,
            )
            .map_err(|error| {
                format!("maintenance unsupported: push constant descriptor layout: {error}")
            })?
    };
    let push_range = [vk::PushConstantRange::default()
        .stage_flags(vk::ShaderStageFlags::COMPUTE)
        .offset(0)
        .size(8)];
    let layout = unsafe {
        device
            .create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(std::slice::from_ref(&descriptor_layout))
                    .push_constant_ranges(&push_range),
                None,
            )
            .map_err(|error| {
                format!("maintenance unsupported: push constant pipeline layout: {error}")
            })?
    };
    let pipeline = unsafe {
        device
            .create_compute_pipelines(
                vk::PipelineCache::null(),
                &[vk::ComputePipelineCreateInfo::default()
                    .stage(
                        vk::PipelineShaderStageCreateInfo::default()
                            .stage(vk::ShaderStageFlags::COMPUTE)
                            .module(shader)
                            .name(c"main"),
                    )
                    .layout(layout)],
                None,
            )
            .map_err(|(_, error)| {
                format!("maintenance unsupported: push constant compute pipeline: {error}")
            })?
            .into_iter()
            .next()
            .ok_or_else(|| {
                "maintenance unsupported: push constant compute pipeline list is empty".to_owned()
            })?
    };
    let (buffer, memory) = create_buffer(
        instance,
        physical,
        device,
        8,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let pointer = unsafe { device.map_memory(memory, 0, 8, vk::MemoryMapFlags::empty()) }
        .map_err(|error| format!("maintenance unsupported: map push constant output: {error}"))?;
    unsafe {
        std::ptr::write_bytes(pointer.cast::<u8>(), 0, 8);
        device.unmap_memory(memory);
    }
    let pool = unsafe {
        device
            .create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(1)
                    .pool_sizes(&[vk::DescriptorPoolSize {
                        ty: vk::DescriptorType::STORAGE_BUFFER,
                        descriptor_count: 1,
                    }]),
                None,
            )
            .map_err(|error| {
                format!("maintenance unsupported: push constant descriptor pool: {error}")
            })?
    };
    let descriptor_set = unsafe {
        device
            .allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(pool)
                    .set_layouts(std::slice::from_ref(&descriptor_layout)),
            )
            .map_err(|error| {
                format!("maintenance unsupported: push constant descriptor set: {error}")
            })?
    }[0];
    let buffer_info = [vk::DescriptorBufferInfo::default()
        .buffer(buffer)
        .offset(0)
        .range(8)];
    let write = [vk::WriteDescriptorSet::default()
        .dst_set(descriptor_set)
        .dst_binding(0)
        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
        .buffer_info(&buffer_info)];
    unsafe { device.update_descriptor_sets(&write, &[]) };
    Ok(PushConstantResources {
        layout,
        pipeline,
        descriptor_set,
    })
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-maintenance-probe")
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

    let mut feature7 = Feature::new(MAINTENANCE_7_STRUCTURE_TYPE);
    let mut feature8 = Feature::new(MAINTENANCE_8_STRUCTURE_TYPE);
    let mut feature9 = Feature::new(MAINTENANCE_9_STRUCTURE_TYPE);
    let mut feature10 = Feature::new(MAINTENANCE_10_STRUCTURE_TYPE);
    let mut feature11 = Feature::new(MAINTENANCE_11_STRUCTURE_TYPE);
    let mut feature12 = Feature::new(MAINTENANCE_12_STRUCTURE_TYPE);
    let mut query_tail: *mut std::ffi::c_void = std::ptr::null_mut();
    if found.maintenance12_extension {
        query_tail = feature12.link(query_tail);
    }
    query_tail = feature11.link(query_tail);
    query_tail = feature10.link(query_tail);
    query_tail = feature9.link(query_tail);
    query_tail = feature8.link(query_tail);
    query_tail = feature7.link(query_tail);
    let mut query_features = vk::PhysicalDeviceFeatures2 {
        p_next: query_tail,
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(found.physical, &mut query_features) };
    for (value, name) in [
        (feature7.enabled, "VK_KHR_maintenance7"),
        (feature8.enabled, "VK_KHR_maintenance8"),
        (feature9.enabled, "VK_KHR_maintenance9"),
        (feature10.enabled, "VK_KHR_maintenance10"),
        (feature11.enabled, "VK_KHR_maintenance11"),
    ] {
        if value == 0 {
            return Err(format!(
                "maintenance unsupported: {name} feature is not available"
            ));
        }
    }
    let maintenance12 = found.maintenance12_extension && feature12.enabled != 0;

    let priorities = [1.0f32];
    let mut queue_infos = Vec::new();
    let mut add_queue = |family: u32| {
        let mut info = vk::DeviceQueueCreateInfo::default().queue_family_index(family);
        info.queue_count = 1;
        if !maintenance12 {
            info.p_queue_priorities = priorities.as_ptr();
        }
        queue_infos.push(info);
    };
    add_queue(found.queue_family);
    if let Some(family) = found.second_family {
        add_queue(family);
    }
    feature7.enabled = 1;
    feature8.enabled = 1;
    feature9.enabled = 1;
    feature10.enabled = 1;
    feature11.enabled = 1;
    feature12.enabled = u32::from(maintenance12);
    let mut device_feature_tail: *mut std::ffi::c_void = std::ptr::null_mut();
    if maintenance12 {
        device_feature_tail = feature12.link(device_feature_tail);
    }
    device_feature_tail = feature11.link(device_feature_tail);
    device_feature_tail = feature10.link(device_feature_tail);
    device_feature_tail = feature9.link(device_feature_tail);
    device_feature_tail = feature8.link(device_feature_tail);
    device_feature_tail = feature7.link(device_feature_tail);
    let mut device_extensions = vec![
        ash::khr::swapchain::NAME.as_ptr(),
        c"VK_KHR_maintenance7".as_ptr(),
        c"VK_KHR_maintenance8".as_ptr(),
        c"VK_KHR_maintenance9".as_ptr(),
        c"VK_KHR_maintenance10".as_ptr(),
        c"VK_KHR_maintenance11".as_ptr(),
    ];
    if maintenance12 {
        device_extensions.push(c"VK_KHR_maintenance12".as_ptr());
    }
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_infos)
        .enabled_extension_names(&device_extensions);
    let mut vulkan13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
    vulkan13.p_next = device_feature_tail;
    device_create.p_next = (&vulkan13 as *const vk::PhysicalDeviceVulkan13Features<'_>).cast();
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let second_queue = found
        .second_family
        .map(|family| unsafe { device.get_device_queue(family, 0) });
    let swapchain_device = ash::khr::swapchain::Device::new(&instance, &device);
    let formats =
        unsafe { surface_instance.get_physical_device_surface_formats(found.physical, surface) }
            .map_err(|error| format!("surface formats: {error}"))?;
    let format = formats.first().copied().unwrap_or(vk::SurfaceFormatKHR {
        format: vk::Format::B8G8R8A8_UNORM,
        color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
    });
    let surface_capabilities = unsafe {
        surface_instance.get_physical_device_surface_capabilities(found.physical, surface)
    }
    .map_err(|error| format!("surface capabilities: {error}"))?;
    let swapchain_extent = if surface_capabilities.current_extent.width != u32::MAX
        && surface_capabilities.current_extent.height != u32::MAX
    {
        surface_capabilities.current_extent
    } else {
        vk::Extent2D {
            width: WIDTH.clamp(
                surface_capabilities.min_image_extent.width,
                surface_capabilities.max_image_extent.width,
            ),
            height: HEIGHT.clamp(
                surface_capabilities.min_image_extent.height,
                surface_capabilities.max_image_extent.height,
            ),
        }
    };
    let swapchain_create = vk::SwapchainCreateInfoKHR::default()
        .surface(surface)
        .min_image_count(2)
        .image_format(format.format)
        .image_color_space(format.color_space)
        .image_extent(swapchain_extent)
        .image_array_layers(1)
        .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
        .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
        .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
        .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
        .present_mode(vk::PresentModeKHR::FIFO)
        .clipped(true);
    let swapchain = unsafe { swapchain_device.create_swapchain(&swapchain_create, None) }
        .map_err(|error| format!("vkCreateSwapchainKHR: {error}"))?;
    let swapchain_images = unsafe { swapchain_device.get_swapchain_images(swapchain) }
        .map_err(|error| format!("swapchain images: {error}"))?;
    let mut views = Vec::new();
    for image in &swapchain_images {
        let view_create = vk::ImageViewCreateInfo::default()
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
            unsafe { device.create_image_view(&view_create, None) }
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
    let render_pass_create = vk::RenderPassCreateInfo::default()
        .attachments(std::slice::from_ref(&attachment))
        .subpasses(std::slice::from_ref(&subpass))
        .dependencies(std::slice::from_ref(&dependency));
    let render_pass = unsafe { device.create_render_pass(&render_pass_create, None) }
        .map_err(|error| format!("render pass: {error}"))?;
    let mut framebuffers = Vec::new();
    for view in &views {
        let framebuffer_create = vk::FramebufferCreateInfo::default()
            .render_pass(render_pass)
            .attachments(std::slice::from_ref(view))
            .width(swapchain_extent.width)
            .height(swapchain_extent.height)
            .layers(1);
        framebuffers.push(
            unsafe { device.create_framebuffer(&framebuffer_create, None) }
                .map_err(|error| format!("framebuffer: {error}"))?,
        );
    }
    let (index_buffer, _index_memory) = create_buffer(
        &instance,
        found.physical,
        &device,
        INDEX_BUFFER_SIZE,
        vk::BufferUsageFlags::INDEX_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let (query_buffer, query_buffer_memory) = create_buffer(
        &instance,
        found.physical,
        &device,
        128 * 8,
        vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let (volume_buffer, volume_buffer_memory) = create_buffer(
        &instance,
        found.physical,
        &device,
        4 * 4 * 2 * 4,
        vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let (access3_buffer, access3_buffer_memory) = create_buffer(
        &instance,
        found.physical,
        &device,
        64,
        vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let (volume, volume_memory) = create_image(
        &instance,
        found.physical,
        &device,
        vk::ImageCreateInfo::default()
            .flags(vk::ImageCreateFlags::from_raw(0x20))
            .image_type(vk::ImageType::TYPE_3D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D {
                width: 4,
                height: 4,
                depth: 2,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED),
    )?;
    let _ = volume_memory;
    let event_empty = unsafe { device.create_event(&vk::EventCreateInfo::default(), None) }
        .map_err(|error| format!("event: {error}"))?;
    let event_dependency = unsafe { device.create_event(&vk::EventCreateInfo::default(), None) }
        .map_err(|error| format!("event: {error}"))?;
    let query_pool = unsafe {
        device.create_query_pool(
            &vk::QueryPoolCreateInfo::default()
                .flags(vk::QueryPoolCreateFlags::from_raw(1))
                .query_type(vk::QueryType::TIMESTAMP)
                .query_count(128),
            None,
        )
    }
    .map_err(|error| format!("query pool: {error}"))?;
    let _ = (
        query_buffer_memory,
        volume_buffer_memory,
        access3_buffer_memory,
    );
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
    let command_buffers = unsafe {
        device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(command_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(2),
            )
            .map_err(|error| format!("command buffer: {error}"))?
    };
    let command_buffer = command_buffers[0];
    let return_command_buffer = command_buffers[1];
    let second_command_pool = match found.second_family {
        Some(family) => Some(unsafe {
            device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default()
                        .queue_family_index(family)
                        .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                    None,
                )
                .map_err(|error| format!("second command pool: {error}"))?
        }),
        None => None,
    };
    let second_command_buffer = match second_command_pool {
        Some(pool) => Some(unsafe {
            device
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(pool)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(1),
                )
                .map_err(|error| format!("second command buffer: {error}"))?[0]
        }),
        None => None,
    };
    let (ownership_image, ownership_memory) = if second_command_pool.is_some() {
        let (image, memory) = create_2d_image(
            &instance,
            found.physical,
            &device,
            vk::Format::R8G8B8A8_UNORM,
            vk::SampleCountFlags::TYPE_1,
            vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC,
        )?;
        (Some(image), Some(memory))
    } else {
        (None, None)
    };
    let push_constant = if maintenance12 {
        Some(create_push_constant_resources(
            &instance,
            found.physical,
            &device,
        )?)
    } else {
        None
    };
    let depth_format = vk::Format::D32_SFLOAT_S8_UINT;
    let (depth_blit, depth_resolve) = if maintenance12 {
        let properties =
            unsafe { instance.get_physical_device_format_properties(found.physical, depth_format) };
        if !properties
            .optimal_tiling_features
            .contains(vk::FormatFeatureFlags::BLIT_SRC | vk::FormatFeatureFlags::BLIT_DST)
        {
            return Err(
                "maintenance unsupported: D32S8 image format lacks depth/stencil blit support"
                    .to_owned(),
            );
        }
        let blit_src = create_2d_image(
            &instance,
            found.physical,
            &device,
            depth_format,
            vk::SampleCountFlags::TYPE_1,
            vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST
                | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        )?;
        let blit_dst = create_2d_image(
            &instance,
            found.physical,
            &device,
            depth_format,
            vk::SampleCountFlags::TYPE_1,
            vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST
                | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        )?;
        let resolve_src = create_2d_image(
            &instance,
            found.physical,
            &device,
            depth_format,
            vk::SampleCountFlags::TYPE_4,
            vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        )?;
        let resolve_dst = create_2d_image(
            &instance,
            found.physical,
            &device,
            depth_format,
            vk::SampleCountFlags::TYPE_1,
            vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        )?;
        (Some((blit_src, blit_dst)), Some((resolve_src, resolve_dst)))
    } else {
        (None, None)
    };
    let _ = (ownership_memory, depth_blit, depth_resolve);

    let acquire_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("acquire semaphore: {error}"))?;
    let render_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("render semaphore: {error}"))?;
    let ownership_out_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("ownership out semaphore: {error}"))?;
    let ownership_back_semaphore =
        unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }
            .map_err(|error| format!("ownership back semaphore: {error}"))?;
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
            if let Some(pool) = second_command_pool {
                device
                    .reset_command_pool(pool, vk::CommandPoolResetFlags::empty())
                    .map_err(|error| format!("reset second command pool: {error}"))?;
            }
            device
                .begin_command_buffer(
                    command_buffer,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| format!("begin command buffer: {error}"))?;
            device.cmd_bind_index_buffer(command_buffer, index_buffer, 0, vk::IndexType::UINT16);
            let query = frames % 128;
            device.cmd_write_timestamp(
                command_buffer,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                query_pool,
                query,
            );
            device.cmd_copy_query_pool_results(
                command_buffer,
                query_pool,
                query,
                1,
                query_buffer,
                u64::from(query) * 8,
                8,
                vk::QueryResultFlags::TYPE_64,
            );
            let access3 = zero_access3();
            let empty = vk::DependencyInfo::default();
            device.cmd_set_event2(command_buffer, event_empty, &empty);
            let mut memory = vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                .dst_stage_mask(vk::PipelineStageFlags2::empty());
            memory.p_next = (&access3 as *const MemoryBarrierAccessFlags3).cast();
            let dependency = vk::DependencyInfo::default()
                .dependency_flags(vk::DependencyFlags::from_raw(DEPENDENCY_ASYMMETRIC_EVENT))
                .memory_barriers(std::slice::from_ref(&memory));
            device.cmd_set_event2(command_buffer, event_dependency, &dependency);
            let wait_memory = vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                .dst_stage_mask(vk::PipelineStageFlags2::TRANSFER);
            let wait_dependency = vk::DependencyInfo::default()
                .dependency_flags(vk::DependencyFlags::from_raw(DEPENDENCY_ASYMMETRIC_EVENT))
                .memory_barriers(std::slice::from_ref(&wait_memory));
            device.cmd_wait_events2(
                command_buffer,
                std::slice::from_ref(&event_dependency),
                std::slice::from_ref(&wait_dependency),
            );
            let event_finish = memory_barrier(
                vk::PipelineStageFlags2::ALL_COMMANDS,
                vk::AccessFlags2::empty(),
            );
            let event_finish =
                vk::DependencyInfo::default().memory_barriers(std::slice::from_ref(&event_finish));
            device.cmd_pipeline_barrier2(command_buffer, &event_finish);
            let buffer_access3 = zero_access3();
            let mut buffer_barrier = vk::BufferMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                .dst_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                .src_access_mask(vk::AccessFlags2::empty())
                .dst_access_mask(vk::AccessFlags2::empty())
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(access3_buffer)
                .offset(0)
                .size(64);
            buffer_barrier.p_next = (&buffer_access3 as *const MemoryBarrierAccessFlags3).cast();
            let buffer_dependency = vk::DependencyInfo::default()
                .buffer_memory_barriers(std::slice::from_ref(&buffer_barrier));
            device.cmd_pipeline_barrier2(command_buffer, &buffer_dependency);
            device.cmd_reset_event(
                command_buffer,
                event_empty,
                vk::PipelineStageFlags::TOP_OF_PIPE,
            );
            device.cmd_reset_event(
                command_buffer,
                event_dependency,
                vk::PipelineStageFlags::TOP_OF_PIPE,
            );
            let slice = |base: u32| vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: base,
                layer_count: 1,
            };
            let both = vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 2,
            };
            let image_barrier_with = |range: vk::ImageSubresourceRange,
                                      old_layout: vk::ImageLayout,
                                      new_layout: vk::ImageLayout,
                                      extended: bool| {
                let mut barrier = vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                    .dst_stage_mask(vk::PipelineStageFlags2::TRANSFER)
                    .src_access_mask(
                        vk::AccessFlags2::TRANSFER_WRITE | vk::AccessFlags2::TRANSFER_READ,
                    )
                    .dst_access_mask(
                        vk::AccessFlags2::TRANSFER_WRITE | vk::AccessFlags2::TRANSFER_READ,
                    )
                    .old_layout(old_layout)
                    .new_layout(new_layout)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(volume)
                    .subresource_range(range);
                if extended {
                    barrier.p_next = (&access3 as *const MemoryBarrierAccessFlags3).cast();
                }
                let info = vk::DependencyInfo::default()
                    .image_memory_barriers(std::slice::from_ref(&barrier));
                device.cmd_pipeline_barrier2(command_buffer, &info);
            };
            let initial = if frames == 0 {
                vk::ImageLayout::UNDEFINED
            } else {
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL
            };
            image_barrier_with(
                slice(0),
                initial,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                true,
            );
            image_barrier_with(
                slice(1),
                initial,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                false,
            );
            device.cmd_clear_color_image(
                command_buffer,
                volume,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &vk::ClearColorValue {
                    float32: [0.25, 0.5, 0.75, 1.0],
                },
                &[slice(0)],
            );
            image_barrier_with(
                both,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                vk::ImageLayout::GENERAL,
                false,
            );
            image_barrier_with(
                slice(1),
                vk::ImageLayout::GENERAL,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                false,
            );
            image_barrier_with(
                slice(1),
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                vk::ImageLayout::GENERAL,
                false,
            );
            image_barrier_with(
                both,
                vk::ImageLayout::GENERAL,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                false,
            );
            device.cmd_copy_image_to_buffer(
                command_buffer,
                volume,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                volume_buffer,
                &[vk::BufferImageCopy {
                    buffer_offset: 0,
                    buffer_row_length: 0,
                    buffer_image_height: 0,
                    image_subresource: vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    },
                    image_offset: vk::Offset3D { x: 0, y: 0, z: 0 },
                    image_extent: vk::Extent3D {
                        width: 4,
                        height: 4,
                        depth: 2,
                    },
                }],
            );
            let finish_barrier = memory_barrier(
                vk::PipelineStageFlags2::TRANSFER,
                vk::AccessFlags2::TRANSFER_WRITE | vk::AccessFlags2::TRANSFER_READ,
            );
            let finish = vk::DependencyInfo::default()
                .memory_barriers(std::slice::from_ref(&finish_barrier));
            device.cmd_pipeline_barrier2(command_buffer, &finish);
            if let Some(resources) = &push_constant {
                let offsets = [0u32, 0];
                device.cmd_bind_descriptor_sets(
                    command_buffer,
                    vk::PipelineBindPoint::COMPUTE,
                    resources.layout,
                    0,
                    std::slice::from_ref(&resources.descriptor_set),
                    &offsets,
                );
                device.cmd_bind_pipeline(
                    command_buffer,
                    vk::PipelineBindPoint::COMPUTE,
                    resources.pipeline,
                );
                let values = [11u32, 22u32];
                let bytes: Vec<u8> = values
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect();
                device.cmd_push_constants(
                    command_buffer,
                    resources.layout,
                    vk::ShaderStageFlags::COMPUTE,
                    0,
                    &bytes,
                );
                device.cmd_dispatch(command_buffer, 1, 1, 1);
            }
            if maintenance12 {
                if let Some(((src, src_memory), (dst, dst_memory))) = &depth_blit {
                    let _ = (src_memory, dst_memory);
                    let depth_stencil = vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL;
                    let transition = |image: vk::Image| {
                        let barrier = image_barrier(
                            image,
                            depth_stencil,
                            vk::ImageLayout::UNDEFINED,
                            vk::ImageLayout::GENERAL,
                            vk::QUEUE_FAMILY_IGNORED,
                            vk::QUEUE_FAMILY_IGNORED,
                        );
                        let info = vk::DependencyInfo::default()
                            .image_memory_barriers(std::slice::from_ref(&barrier));
                        device.cmd_pipeline_barrier2(command_buffer, &info);
                    };
                    transition(*src);
                    transition(*dst);
                    for aspect in [vk::ImageAspectFlags::DEPTH, vk::ImageAspectFlags::STENCIL] {
                        let blit = vk::ImageBlit {
                            src_subresource: vk::ImageSubresourceLayers {
                                aspect_mask: aspect,
                                mip_level: 0,
                                base_array_layer: 0,
                                layer_count: 1,
                            },
                            src_offsets: [
                                vk::Offset3D { x: 0, y: 0, z: 0 },
                                vk::Offset3D { x: 4, y: 4, z: 1 },
                            ],
                            dst_subresource: vk::ImageSubresourceLayers {
                                aspect_mask: aspect,
                                mip_level: 0,
                                base_array_layer: 0,
                                layer_count: 1,
                            },
                            dst_offsets: [
                                vk::Offset3D { x: 0, y: 0, z: 0 },
                                vk::Offset3D { x: 4, y: 4, z: 1 },
                            ],
                        };
                        device.cmd_blit_image(
                            command_buffer,
                            *src,
                            vk::ImageLayout::GENERAL,
                            *dst,
                            vk::ImageLayout::GENERAL,
                            std::slice::from_ref(&blit),
                            vk::Filter::NEAREST,
                        );
                    }
                }
                if let Some(((src, src_memory), (dst, dst_memory))) = &depth_resolve {
                    let _ = (src_memory, dst_memory);
                    let depth = vk::ImageAspectFlags::DEPTH;
                    let transition = |image: vk::Image| {
                        let barrier = image_barrier(
                            image,
                            depth,
                            vk::ImageLayout::UNDEFINED,
                            vk::ImageLayout::GENERAL,
                            vk::QUEUE_FAMILY_IGNORED,
                            vk::QUEUE_FAMILY_IGNORED,
                        );
                        let info = vk::DependencyInfo::default()
                            .image_memory_barriers(std::slice::from_ref(&barrier));
                        device.cmd_pipeline_barrier2(command_buffer, &info);
                    };
                    transition(*src);
                    transition(*dst);
                    let mode = ResolveImageModeInfo {
                        s_type: RESOLVE_MODE_STRUCTURE_TYPE,
                        p_next: std::ptr::null(),
                        flags: 0,
                        resolve_mode: 1,
                        stencil_resolve_mode: 0,
                    };
                    let region = vk::ImageResolve2::default()
                        .src_subresource(vk::ImageSubresourceLayers {
                            aspect_mask: depth,
                            mip_level: 0,
                            base_array_layer: 0,
                            layer_count: 1,
                        })
                        .src_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
                        .dst_subresource(vk::ImageSubresourceLayers {
                            aspect_mask: depth,
                            mip_level: 0,
                            base_array_layer: 0,
                            layer_count: 1,
                        })
                        .dst_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
                        .extent(vk::Extent3D {
                            width: 4,
                            height: 4,
                            depth: 1,
                        });
                    let info = vk::ResolveImageInfo2::default()
                        .src_image(*src)
                        .src_image_layout(vk::ImageLayout::GENERAL)
                        .dst_image(*dst)
                        .dst_image_layout(vk::ImageLayout::GENERAL)
                        .regions(std::slice::from_ref(&region));
                    let mut info = info;
                    info.p_next = (&mode as *const ResolveImageModeInfo).cast();
                    device.cmd_resolve_image2(command_buffer, &info);
                }
            }
            if let (Some(image), Some(_), Some(_)) =
                (ownership_image, second_queue, ownership_memory)
            {
                if frames == 0 {
                    let initial = image_barrier(
                        image,
                        vk::ImageAspectFlags::COLOR,
                        vk::ImageLayout::UNDEFINED,
                        vk::ImageLayout::GENERAL,
                        vk::QUEUE_FAMILY_IGNORED,
                        vk::QUEUE_FAMILY_IGNORED,
                    );
                    let info = vk::DependencyInfo::default()
                        .image_memory_barriers(std::slice::from_ref(&initial));
                    device.cmd_pipeline_barrier2(command_buffer, &info);
                }
                let release = image_barrier(
                    image,
                    vk::ImageAspectFlags::COLOR,
                    vk::ImageLayout::GENERAL,
                    vk::ImageLayout::GENERAL,
                    found.queue_family,
                    found.second_family.expect("second queue family exists"),
                );
                let info = vk::DependencyInfo::default()
                    .dependency_flags(vk::DependencyFlags::from_raw(
                        DEPENDENCY_QUEUE_FAMILY_OWNERSHIP_ALL_STAGES,
                    ))
                    .image_memory_barriers(std::slice::from_ref(&release));
                device.cmd_pipeline_barrier2(command_buffer, &info);
            }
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
            if let (Some(second_queue), Some(second_command_buffer), Some(image)) =
                (second_queue, second_command_buffer, ownership_image)
            {
                let family = found.second_family.expect("second queue family exists");
                device
                    .begin_command_buffer(
                        second_command_buffer,
                        &vk::CommandBufferBeginInfo::default()
                            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                    )
                    .map_err(|error| format!("begin second command buffer: {error}"))?;
                let acquire = image_barrier(
                    image,
                    vk::ImageAspectFlags::COLOR,
                    vk::ImageLayout::GENERAL,
                    vk::ImageLayout::GENERAL,
                    found.queue_family,
                    family,
                );
                let acquire_info = vk::DependencyInfo::default()
                    .dependency_flags(vk::DependencyFlags::from_raw(
                        DEPENDENCY_QUEUE_FAMILY_OWNERSHIP_ALL_STAGES,
                    ))
                    .image_memory_barriers(std::slice::from_ref(&acquire));
                device.cmd_pipeline_barrier2(second_command_buffer, &acquire_info);
                let release = image_barrier(
                    image,
                    vk::ImageAspectFlags::COLOR,
                    vk::ImageLayout::GENERAL,
                    vk::ImageLayout::GENERAL,
                    family,
                    found.queue_family,
                );
                let release_info = vk::DependencyInfo::default()
                    .dependency_flags(vk::DependencyFlags::from_raw(
                        DEPENDENCY_QUEUE_FAMILY_OWNERSHIP_ALL_STAGES,
                    ))
                    .image_memory_barriers(std::slice::from_ref(&release));
                device.cmd_pipeline_barrier2(second_command_buffer, &release_info);
                device
                    .end_command_buffer(second_command_buffer)
                    .map_err(|error| format!("end second command buffer: {error}"))?;
                device
                    .begin_command_buffer(
                        return_command_buffer,
                        &vk::CommandBufferBeginInfo::default()
                            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                    )
                    .map_err(|error| format!("begin return command buffer: {error}"))?;
                let return_acquire = image_barrier(
                    image,
                    vk::ImageAspectFlags::COLOR,
                    vk::ImageLayout::GENERAL,
                    vk::ImageLayout::GENERAL,
                    family,
                    found.queue_family,
                );
                let return_info = vk::DependencyInfo::default()
                    .dependency_flags(vk::DependencyFlags::from_raw(
                        DEPENDENCY_QUEUE_FAMILY_OWNERSHIP_ALL_STAGES,
                    ))
                    .image_memory_barriers(std::slice::from_ref(&return_acquire));
                device.cmd_pipeline_barrier2(return_command_buffer, &return_info);
                device
                    .end_command_buffer(return_command_buffer)
                    .map_err(|error| format!("end return command buffer: {error}"))?;
                let first = vk::SubmitInfo::default()
                    .wait_semaphores(std::slice::from_ref(&acquire_semaphore))
                    .wait_dst_stage_mask(&wait_stages)
                    .command_buffers(std::slice::from_ref(&command_buffer))
                    .signal_semaphores(std::slice::from_ref(&ownership_out_semaphore));
                device
                    .queue_submit(queue, &[first], vk::Fence::null())
                    .map_err(|error| format!("submit: {error}"))?;
                let transfer_stages = [vk::PipelineStageFlags::TRANSFER];
                let second = vk::SubmitInfo::default()
                    .wait_semaphores(std::slice::from_ref(&ownership_out_semaphore))
                    .wait_dst_stage_mask(&transfer_stages)
                    .command_buffers(std::slice::from_ref(&second_command_buffer))
                    .signal_semaphores(std::slice::from_ref(&ownership_back_semaphore));
                device
                    .queue_submit(second_queue, &[second], vk::Fence::null())
                    .map_err(|error| format!("submit second: {error}"))?;
                let third = vk::SubmitInfo::default()
                    .wait_semaphores(std::slice::from_ref(&ownership_back_semaphore))
                    .wait_dst_stage_mask(&transfer_stages)
                    .command_buffers(std::slice::from_ref(&return_command_buffer))
                    .signal_semaphores(std::slice::from_ref(&render_semaphore));
                device
                    .queue_submit(queue, &[third], vk::Fence::null())
                    .map_err(|error| format!("submit return: {error}"))?;
            } else {
                let submit = vk::SubmitInfo::default()
                    .wait_semaphores(std::slice::from_ref(&acquire_semaphore))
                    .wait_dst_stage_mask(&wait_stages)
                    .command_buffers(std::slice::from_ref(&command_buffer))
                    .signal_semaphores(std::slice::from_ref(&render_semaphore));
                device
                    .queue_submit(queue, &[submit], vk::Fence::null())
                    .map_err(|error| format!("submit: {error}"))?;
            }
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
            if let Some(second_queue) = second_queue {
                device
                    .queue_wait_idle(second_queue)
                    .map_err(|error| format!("second queue idle: {error}"))?;
            }
        }
        frames += 1;
        std::thread::sleep(std::time::Duration::from_millis(20));
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        device.device_wait_idle().ok();
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
