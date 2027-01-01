use ash::vk::{self, Handle};
use godray_core::{ObjectId, ObjectKind};
use godray_model::vulkan::{
    CommandPool, CustomBorderColorEvent, CustomBorderColorOp, DedicatedMemory,
    DescriptorBindingContent, DescriptorBufferLayout, DescriptorContent, DescriptorKind,
    DescriptorSet, DescriptorSetLayout, HostDescriptorRange, HostDescriptorWrite, Memory, Object,
    QueryKind, ResourceDescriptor, Semaphore,
};

use crate::layer::deferred::{self, Effect, SubmissionOutcome};
use crate::layer::state::{self, AttachmentLayouts, ResourceEntry, tables};
use crate::layer::translate;

const TRANSFER_USAGE: vk::BufferUsageFlags = vk::BufferUsageFlags::from_raw(
    vk::BufferUsageFlags::TRANSFER_SRC.as_raw() | vk::BufferUsageFlags::TRANSFER_DST.as_raw(),
);
const IMAGE_TRANSFER_USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::TRANSFER_SRC.as_raw() | vk::ImageUsageFlags::TRANSFER_DST.as_raw(),
);
const MICROMAP_STORAGE_USAGE: u32 = 0x0100_0000;

fn handle_of<H: Handle>(handle: H) -> usize {
    handle.as_raw() as usize
}

fn buffer_memory_size(
    next: &crate::layer::ffi::DeviceNext,
    device: vk::Device,
    buffer: vk::Buffer,
) -> u64 {
    let Some(query) = next.get_buffer_memory_requirements else {
        return 0;
    };
    let mut requirements = vk::MemoryRequirements::default();
    unsafe { query(device, buffer, &mut requirements) };
    requirements.size
}

fn image_memory_size(
    next: &crate::layer::ffi::DeviceNext,
    device: vk::Device,
    image: vk::Image,
) -> u64 {
    let Some(query) = next.get_image_memory_requirements else {
        return 0;
    };
    let mut requirements = vk::MemoryRequirements::default();
    unsafe { query(device, image, &mut requirements) };
    requirements.size
}

fn with_usage<'a>(info: &vk::BufferCreateInfo<'a>) -> vk::BufferCreateInfo<'a> {
    let mut patched = *info;
    patched.usage |= TRANSFER_USAGE;
    if patched.usage.as_raw() & MICROMAP_STORAGE_USAGE != 0 {
        patched.usage |= vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
    }
    patched
}

fn transient_attachment(usage: vk::ImageUsageFlags) -> bool {
    usage.contains(vk::ImageUsageFlags::TRANSIENT_ATTACHMENT)
}

fn attachment_image_info<'a>(
    image: &vk::FramebufferAttachmentImageInfo<'_>,
    format: u32,
    samples: u32,
    usage: vk::ImageUsageFlags,
) -> vk::ImageCreateInfo<'a> {
    vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(vk::Format::from_raw(format as i32))
        .extent(vk::Extent3D {
            width: image.width,
            height: image.height,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(image.layer_count.max(1))
        .samples(vk::SampleCountFlags::from_raw(samples))
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
}

struct ImageCreateChain {
    nodes: Vec<Box<[u64]>>,
}

impl ImageCreateChain {
    fn clone_and_patch(
        mut next: *const std::ffi::c_void,
        usage: Option<u64>,
        flags: Option<u64>,
    ) -> Option<Self> {
        let mut sources = Vec::new();
        while !next.is_null() {
            let header = unsafe { &*next.cast::<StructureHeader>() };
            let size = image_create_chain_node_size(header.s_type)?;
            sources.push((next.cast::<u8>(), header.s_type, size));
            next = header.p_next;
        }
        let mut nodes = Vec::with_capacity(sources.len());
        for (source, structure_type, size) in sources {
            let words = size.div_ceil(size_of::<u64>());
            let mut storage = vec![0u64; words].into_boxed_slice();
            unsafe {
                std::ptr::copy_nonoverlapping(source, storage.as_mut_ptr().cast::<u8>(), size);
            }
            let base = storage.as_mut_ptr().cast::<u8>();
            if structure_type
                == godray_model::vulkan::extended_flags::IMAGE_USAGE_FLAGS_2_CREATE_INFO_KHR
                && let Some(usage) = usage
            {
                unsafe {
                    (*base
                        .cast::<godray_model::vulkan::extended_flags::ImageUsageFlags2CreateInfoKhr>(
                    ))
                    .usage = usage;
                }
            }
            if structure_type
                == godray_model::vulkan::extended_flags::IMAGE_CREATE_FLAGS_2_CREATE_INFO_KHR
                && let Some(flags) = flags
            {
                unsafe {
                    (*base
                        .cast::<godray_model::vulkan::extended_flags::ImageCreateFlags2CreateInfoKhr>(
                    ))
                    .flags = flags;
                }
            }
            nodes.push(storage);
        }
        for index in 0..nodes.len() {
            let next = nodes.get(index + 1).map_or(std::ptr::null(), |node| {
                node.as_ptr().cast::<std::ffi::c_void>()
            });
            let base = nodes[index].as_mut_ptr().cast::<u8>();
            unsafe {
                *base
                    .add(std::mem::offset_of!(StructureHeader, p_next))
                    .cast::<*const std::ffi::c_void>() = next;
            }
        }
        Some(Self { nodes })
    }

    fn head(&self) -> *const std::ffi::c_void {
        self.nodes
            .first()
            .map_or(std::ptr::null(), |node| node.as_ptr().cast())
    }
}

fn image_create_chain_node_size(structure_type: i32) -> Option<usize> {
    Some(match structure_type {
        value if value == vk::StructureType::EXTERNAL_MEMORY_IMAGE_CREATE_INFO.as_raw() => {
            size_of::<vk::ExternalMemoryImageCreateInfo<'static>>()
        }
        value if value == vk::StructureType::EXTERNAL_FORMAT_ANDROID.as_raw() => {
            size_of::<vk::ExternalFormatANDROID>()
        }
        value if value == vk::StructureType::IMAGE_FORMAT_LIST_CREATE_INFO.as_raw() => {
            size_of::<vk::ImageFormatListCreateInfo<'static>>()
        }
        value if value == vk::StructureType::IMAGE_STENCIL_USAGE_CREATE_INFO.as_raw() => {
            size_of::<vk::ImageStencilUsageCreateInfo<'static>>()
        }
        value if value == crate::layer::video::ST_VIDEO_PROFILE_LIST_INFO => {
            size_of::<vk::VideoProfileListInfoKHR<'static>>()
        }
        value if value == vk::StructureType::OPTICAL_FLOW_IMAGE_FORMAT_INFO_NV.as_raw() => {
            size_of::<vk::OpticalFlowImageFormatInfoNV>()
        }
        value
            if value == crate::layer::translate::VIDEO_ENCODE_DOWNSAMPLED_PICTURE_IMAGE_CREATE_INFO_NV =>
        {
            size_of::<crate::layer::translate::VideoEncodeDownsampledPictureImageCreateInfoRaw>()
        }
        value if value == crate::layer::translate::IMAGE_TILING_CONTROL_CREATE_INFO_EXT => {
            size_of::<crate::layer::translate::ImageTilingControlCreateInfoExtRaw>()
        }
        value if value == vk::StructureType::IMAGE_COMPRESSION_CONTROL_EXT.as_raw() => {
            size_of::<vk::ImageCompressionControlEXT>()
        }
        value
            if value
                == godray_model::vulkan::extended_flags::IMAGE_CREATE_FLAGS_2_CREATE_INFO_KHR =>
        {
            size_of::<godray_model::vulkan::extended_flags::ImageCreateFlags2CreateInfoKhr>()
        }
        value
            if value
                == godray_model::vulkan::extended_flags::IMAGE_USAGE_FLAGS_2_CREATE_INFO_KHR =>
        {
            size_of::<godray_model::vulkan::extended_flags::ImageUsageFlags2CreateInfoKhr>()
        }
        value
            if value
                == godray_model::vulkan::extended_flags::IMAGE_STENCIL_USAGE_2_CREATE_INFO_KHR =>
        {
            size_of::<godray_model::vulkan::extended_flags::ImageStencilUsage2CreateInfoKhr>()
        }
        value
            if value
                == vk::StructureType::IMAGE_DRM_FORMAT_MODIFIER_LIST_CREATE_INFO_EXT.as_raw() =>
        {
            size_of::<vk::ImageDrmFormatModifierListCreateInfoEXT<'static>>()
        }
        value
            if value
                == vk::StructureType::IMAGE_DRM_FORMAT_MODIFIER_EXPLICIT_CREATE_INFO_EXT
                    .as_raw() =>
        {
            size_of::<vk::ImageDrmFormatModifierExplicitCreateInfoEXT<'static>>()
        }
        _ => return None,
    })
}

fn effective_image_usage(info: &vk::ImageCreateInfo<'_>) -> (u64, bool) {
    let usage2 = unsafe {
        crate::layer::ffi::chain_find::<
            godray_model::vulkan::extended_flags::ImageUsageFlags2CreateInfoKhr,
        >(
            info.p_next,
            godray_model::vulkan::extended_flags::IMAGE_USAGE_FLAGS_2_CREATE_INFO_KHR,
        )
    }
    .map(|pointer| unsafe { (*pointer).usage });
    (
        usage2.unwrap_or_else(|| u64::from(info.usage.as_raw())),
        usage2.is_some(),
    )
}

fn effective_image_create_flags(info: &vk::ImageCreateInfo<'_>) -> (u64, bool) {
    let flags2 = unsafe {
        crate::layer::ffi::chain_find::<
            godray_model::vulkan::extended_flags::ImageCreateFlags2CreateInfoKhr,
        >(
            info.p_next,
            godray_model::vulkan::extended_flags::IMAGE_CREATE_FLAGS_2_CREATE_INFO_KHR,
        )
    }
    .map(|pointer| unsafe { (*pointer).flags });
    (
        flags2.unwrap_or_else(|| u64::from(info.flags.as_raw())),
        flags2.is_some(),
    )
}

fn safe_image_usage(
    device: vk::Device,
    info: &vk::ImageCreateInfo<'_>,
    usage: u64,
    flags: u64,
) -> (u64, u64) {
    if transient_attachment(vk::ImageUsageFlags::from_raw(usage as u32)) {
        return (usage, flags);
    }
    let mut wanted = usage | u64::from(IMAGE_TRANSFER_USAGE.as_raw());
    if info.samples != vk::SampleCountFlags::TYPE_1 {
        wanted |= u64::from(vk::ImageUsageFlags::SAMPLED.as_raw());
    }
    let usage = if state::image_format_supports_shared(
        device,
        info,
        vk::ImageUsageFlags::from_raw(wanted as u32),
    ) {
        wanted
    } else {
        usage
    };
    let flags = if info.samples != vk::SampleCountFlags::TYPE_1
        && usage & u64::from(vk::ImageUsageFlags::SAMPLED.as_raw()) != 0
    {
        flags | u64::from(vk::ImageCreateFlags::MUTABLE_FORMAT.as_raw())
    } else {
        flags
    };
    (usage, flags)
}

pub unsafe extern "system" fn create_buffer(
    device: vk::Device,
    create_info: *const vk::BufferCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    buffer: *mut vk::Buffer,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    if create_info.is_null() || buffer.is_null() {
        return unsafe { (next.create_buffer)(device, create_info, allocator, buffer) };
    }
    let original = unsafe { *create_info };
    let usage2 = unsafe {
        crate::layer::ffi::chain_find::<vk::BufferUsageFlags2CreateInfoKHR<'static>>(
            original.p_next,
            vk::StructureType::BUFFER_USAGE_FLAGS_2_CREATE_INFO_KHR.as_raw(),
        )
        .map(|info| *info)
    };
    let effective = usage2
        .map(|info| info.usage.as_raw())
        .unwrap_or_else(|| u64::from(original.usage.as_raw()));
    let micromap_storage = effective & u64::from(MICROMAP_STORAGE_USAGE) != 0;
    let patches = with_usage(&original);
    let capturing = state::tables().capturing();
    let patched = capturing && (usage2.is_some() || patches.usage != original.usage);
    let mut patched_usage2 = usage2;
    let mut patched_info = patches;
    if let Some(info) = patched_usage2.as_mut() {
        let mut usage = info.usage.as_raw() | u64::from(TRANSFER_USAGE.as_raw());
        if micromap_storage {
            usage |= u64::from(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS.as_raw());
        }
        info.usage = vk::BufferUsageFlags2KHR::from_raw(usage);
        patched_info.p_next =
            info as *const vk::BufferUsageFlags2CreateInfoKHR<'_> as *const std::ffi::c_void;
    }
    let mut info = create_info;
    if patched {
        info = &patched_info;
    }
    let mut result = unsafe { (next.create_buffer)(device, info, allocator, buffer) };
    if !capturing {
        return result;
    }
    let mut used = if usage2.is_some() {
        let mut usage = effective | u64::from(TRANSFER_USAGE.as_raw());
        if micromap_storage {
            usage |= u64::from(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS.as_raw());
        }
        usage
    } else {
        u64::from(patches.usage.as_raw())
    };
    if patched && result != vk::Result::SUCCESS {
        result = unsafe { (next.create_buffer)(device, create_info, allocator, buffer) };
        used = effective;
    }
    if result != vk::Result::SUCCESS {
        return result;
    }
    let readable = used & u64::from(vk::BufferUsageFlags::TRANSFER_SRC.as_raw()) != 0;
    let created = unsafe { *buffer };
    let sparse = original
        .flags
        .contains(vk::BufferCreateFlags::SPARSE_BINDING);
    let mut object_model = translate::buffer(&original);
    object_model.usage = used;
    object_model.usage_flags2 = usage2.is_some();
    let object = Object::Buffer(object_model);
    let entry = ResourceEntry::Buffer {
        device: device.as_raw() as usize,
        size: original.size,
        sparse,
        readable,
        owner: crate::layer::state::Ownership::of(original.sharing_mode),
    };
    state::register_object_shared(
        device,
        ObjectKind::Buffer,
        handle_of(created),
        object,
        entry,
    );
    if sparse && created != vk::Buffer::null() {
        state::probe_sparse_buffer_shared(device, created);
    }
    result
}

pub unsafe extern "system" fn destroy_buffer(
    device: vk::Device,
    buffer: vk::Buffer,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    state::settle_handle(ObjectKind::Buffer, handle_of(buffer));
    unsafe { (next.destroy_buffer)(device, buffer, allocator) };
    state::destroy_object_shared(ObjectKind::Buffer, handle_of(buffer));
}

fn tracked_layouts(
    mip_levels: u32,
    array_layers: u32,
    aspects: u32,
    layout: u32,
    joint_depth_stencil: bool,
) -> godray_model::vulkan::SubresourceLayouts {
    match godray_model::vulkan::SubresourceLayouts::new(
        mip_levels,
        array_layers,
        aspects,
        layout,
        joint_depth_stencil,
    ) {
        Ok(layouts) => layouts,
        Err(error) => {
            state::blocker_now(format!(
                "the captured image declares {mip_levels} mip levels and {array_layers} array layers, which the capture format rejects ({error}), so its layout tracking is incomplete and replay refuses this capture"
            ));
            godray_model::vulkan::SubresourceLayouts::new(
                1,
                1,
                aspects,
                layout,
                joint_depth_stencil,
            )
            .expect("single subresource layout always fits")
        }
    }
}

pub unsafe extern "system" fn create_image(
    device: vk::Device,
    create_info: *const vk::ImageCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    image: *mut vk::Image,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    if create_info.is_null() || image.is_null() {
        return unsafe { (next.create_image)(device, create_info, allocator, image) };
    }
    let original = unsafe { *create_info };
    let capturing = state::tables().capturing();
    let (original_usage, usage_flags2) = effective_image_usage(&original);
    let (original_flags, create_flags2) = effective_image_create_flags(&original);
    let mut used_usage = original_usage;
    let mut used_flags = original_flags;
    let mut chain = None;
    let mut patches = original;
    let mut patched = false;
    if capturing {
        let (usage, flags) = safe_image_usage(device, &original, original_usage, original_flags);
        if usage != original_usage || flags != original_flags {
            let mut patched_chain = true;
            if usage_flags2 || create_flags2 {
                match ImageCreateChain::clone_and_patch(
                    original.p_next,
                    usage_flags2.then_some(usage),
                    create_flags2.then_some(flags),
                ) {
                    Some(cloned) => chain = Some(cloned),
                    None => {
                        state::warning_now(
                            "the captured image creation carried an unknown pNext structure together with extended flags, so godray keeps the captured usage and flags without injecting transfer usage"
                                .to_owned(),
                        );
                        patched_chain = false;
                    }
                }
            }
            if patched_chain {
                patches.usage = vk::ImageUsageFlags::from_raw(usage as u32);
                patches.flags = vk::ImageCreateFlags::from_raw(flags as u32);
                if let Some(chain) = chain.as_ref() {
                    patches.p_next = chain.head();
                }
                patched = true;
                used_usage = usage;
                used_flags = flags;
            }
        }
    }
    let mut info = create_info;
    if patched {
        info = &patches;
    }
    let mut result = unsafe { (next.create_image)(device, info, allocator, image) };
    if !capturing {
        return result;
    }
    let mut used = if patched { patches } else { original };
    if patched && result != vk::Result::SUCCESS {
        result = unsafe { (next.create_image)(device, create_info, allocator, image) };
        used = original;
        used_usage = original_usage;
        used_flags = original_flags;
    }
    if result != vk::Result::SUCCESS {
        return result;
    }
    let created = unsafe { *image };
    let external_format = translate::image_external_format(&used);
    let route = external_format
        .map(|external| crate::layer::android::migration_route(external, used_usage as u32));
    let migration_sampled = matches!(
        route,
        Some(crate::layer::android::MigrationRoute::Sampled { .. })
    );
    let migration_format = match route {
        Some(crate::layer::android::MigrationRoute::Copy { format })
        | Some(crate::layer::android::MigrationRoute::Sampled { format }) => Some(format),
        _ => None,
    };
    if let Some(format) = external_format
        && migration_format.is_none()
    {
        state::blocker_now(crate::layer::android::external_format_blocker(
            format,
            used_usage as u32,
        ));
    }
    let readable = used_usage & u64::from(vk::ImageUsageFlags::TRANSFER_SRC.as_raw()) != 0;
    let effective_format = migration_format.unwrap_or(used.format.as_raw() as u32);
    let pixel_format = translate::pixel_format(vk::Format::from_raw(effective_format as i32));
    let aspects = pixel_format.map_or(godray_model::vulkan::layout::ALL_ASPECTS, |format| {
        godray_model::vulkan::layout::aspect_mask(format)
    });
    let joint = state::device_features_shared(device)
        .is_some_and(|features| !features.separate_depth_stencil_layouts)
        && pixel_format.is_some_and(godray_image::PixelFormat::combines_depth_stencil);
    let sparse = used_flags & u64::from(godray_model::vulkan::object::SPARSE_BINDING_FLAG) != 0;
    let entry = ResourceEntry::Image {
        device: device.as_raw() as usize,
        format: effective_format,
        pixel_format,
        extent: [used.extent.width, used.extent.height, used.extent.depth],
        mip_levels: used.mip_levels,
        array_layers: used.array_layers,
        samples: used.samples.as_raw(),
        usage: used_usage as u32,
        linear: used.tiling == vk::ImageTiling::LINEAR,
        sparse,
        layouts: tracked_layouts(
            used.mip_levels,
            if used.image_type == vk::ImageType::TYPE_3D
                && used_flags
                    & u64::from(godray_model::vulkan::object::IMAGE_CREATE_2D_ARRAY_COMPATIBLE_BIT)
                    != 0
            {
                used.extent.depth.max(1)
            } else {
                used.array_layers
            },
            aspects,
            used.initial_layout.as_raw() as u32,
            joint,
        ),
        swapchain: false,
        readable,
        sampled: used_usage & u64::from(vk::ImageUsageFlags::SAMPLED.as_raw()) != 0,
        mutable: used_flags & u64::from(vk::ImageCreateFlags::MUTABLE_FORMAT.as_raw()) != 0,
        owner: crate::layer::state::Ownership::of(used.sharing_mode),
        android: None,
        sampled_migration: if migration_sampled {
            external_format
        } else {
            None
        },
    };
    let mut image = translate::image(&used);
    image.external_properties = external_format.and_then(crate::layer::android::properties);
    image.migration_format = migration_format;
    image.migration_sampled = migration_sampled;
    state::register_object_shared(
        device,
        ObjectKind::Image,
        handle_of(created),
        Object::Image(image),
        entry,
    );
    if sparse && created != vk::Image::null() {
        state::probe_sparse_image_shared(device, created);
    }
    result
}

pub unsafe extern "system" fn destroy_image(
    device: vk::Device,
    image: vk::Image,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    state::settle_handle(ObjectKind::Image, handle_of(image));
    unsafe { (next.destroy_image)(device, image, allocator) };
    state::destroy_object_shared(ObjectKind::Image, handle_of(image));
}

pub unsafe extern "system" fn create_image_view(
    device: vk::Device,
    create_info: *const vk::ImageViewCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    image_view: *mut vk::ImageView,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.create_image_view)(device, create_info, allocator, image_view) };
    if result != vk::Result::SUCCESS || image_view.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    let object = Object::ImageView(translate::image_view(info));
    let image = match &object {
        Object::ImageView(view) => view.image,
        _ => godray_core::ObjectId::NONE,
    };
    state::register_object_shared(
        device,
        ObjectKind::ImageView,
        handle_of(unsafe { *image_view }),
        object,
        ResourceEntry::View { image },
    );
    result
}

pub unsafe extern "system" fn destroy_image_view(
    device: vk::Device,
    image_view: vk::ImageView,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_image_view)(device, image_view, allocator) };
    state::destroy_object_shared(ObjectKind::ImageView, handle_of(image_view));
}

pub unsafe extern "system" fn create_buffer_view(
    device: vk::Device,
    create_info: *const vk::BufferViewCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    buffer_view: *mut vk::BufferView,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.create_buffer_view)(device, create_info, allocator, buffer_view) };
    if result != vk::Result::SUCCESS || buffer_view.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    let buffer = state::object_id_of(ObjectKind::Buffer, handle_of(info.buffer));
    let object = Object::BufferView(translate::buffer_view(info, buffer));
    state::register_object_shared(
        device,
        ObjectKind::BufferView,
        handle_of(unsafe { *buffer_view }),
        object,
        ResourceEntry::BufferView { buffer },
    );
    result
}

pub unsafe extern "system" fn destroy_buffer_view(
    device: vk::Device,
    buffer_view: vk::BufferView,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_buffer_view)(device, buffer_view, allocator) };
    state::destroy_object_shared(ObjectKind::BufferView, handle_of(buffer_view));
}

pub unsafe extern "system" fn create_sampler(
    device: vk::Device,
    create_info: *const vk::SamplerCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    sampler: *mut vk::Sampler,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.create_sampler)(device, create_info, allocator, sampler) };
    if result != vk::Result::SUCCESS || sampler.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let object = Object::Sampler(translate::sampler(unsafe { &*create_info }));
    state::register_object_shared(
        device,
        ObjectKind::Sampler,
        handle_of(unsafe { *sampler }),
        object,
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn create_shaders(
    device: vk::Device,
    create_info_count: u32,
    create_infos: *const vk::ShaderCreateInfoEXT<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    shaders: *mut vk::ShaderEXT,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(next.create_shaders, "vkCreateShadersEXT") else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info_count, create_infos, allocator, shaders) };
    if result != vk::Result::SUCCESS
        || shaders.is_null()
        || create_infos.is_null()
        || create_info_count == 0
    {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let infos = unsafe { std::slice::from_raw_parts(create_infos, create_info_count as usize) };
    let created = unsafe { std::slice::from_raw_parts(shaders, create_info_count as usize) };
    let ids: Vec<godray_core::ObjectId> = created
        .iter()
        .map(|shader| state::allocate_object_id(ObjectKind::ShaderObject, handle_of(*shader)))
        .collect();
    let linked: Vec<godray_core::ObjectId> = infos
        .iter()
        .zip(ids.iter())
        .filter(|(info, _)| {
            vk::ShaderCreateFlagsEXT::from_raw(info.flags.as_raw())
                .contains(vk::ShaderCreateFlagsEXT::LINK_STAGE)
        })
        .map(|(_, id)| *id)
        .collect();
    let link_group = if create_info_count > 1 && linked.len() > 1 {
        linked
            .iter()
            .map(|id| id.raw())
            .min()
            .expect("linked shader object set is not empty")
    } else {
        0
    };
    for ((info, shader), id) in infos.iter().zip(created.iter()).zip(ids.iter()) {
        let linked_member = vk::ShaderCreateFlagsEXT::from_raw(info.flags.as_raw())
            .contains(vk::ShaderCreateFlagsEXT::LINK_STAGE)
            && link_group != 0;
        let object = Object::ShaderObject(translate::shader_object(
            info,
            if linked_member { link_group } else { 0 },
        ));
        state::register_allocated_object_shared(
            *id,
            device,
            handle_of(*shader),
            object,
            ResourceEntry::Other,
        );
    }
    result
}

pub unsafe extern "system" fn destroy_shader(
    device: vk::Device,
    shader: vk::ShaderEXT,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(next.destroy_shader, "vkDestroyShaderEXT") else {
        return;
    };
    unsafe { destroy(device, shader, allocator) };
    state::destroy_object_shared(ObjectKind::ShaderObject, handle_of(shader));
}

pub unsafe extern "system" fn create_sampler_ycbcr_conversion(
    device: vk::Device,
    create_info: *const vk::SamplerYcbcrConversionCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    conversion: *mut vk::SamplerYcbcrConversion,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_sampler_ycbcr_conversion,
        "vkCreateSamplerYcbcrConversion",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, conversion) };
    if result != vk::Result::SUCCESS || conversion.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let mut object = Object::SamplerYcbcrConversion(translate::sampler_ycbcr_conversion(unsafe {
        &*create_info
    }));
    if let Object::SamplerYcbcrConversion(conversion) = &mut object
        && let Some(external) = conversion.external_format
    {
        conversion.migration = crate::layer::android::properties(external);
    }
    let external_format = match &object {
        Object::SamplerYcbcrConversion(conversion) => conversion.external_format,
        _ => None,
    };
    state::register_object_shared(
        device,
        ObjectKind::SamplerYcbcrConversion,
        handle_of(unsafe { *conversion }),
        object,
        ResourceEntry::Other,
    );
    let id = state::object_id_of(
        ObjectKind::SamplerYcbcrConversion,
        handle_of(unsafe { *conversion }),
    );
    if let Some(format) = external_format
        && crate::layer::android::properties(format).is_none()
    {
        state::blocker_now(crate::layer::android::sampler_ycbcr_blocker(id, format));
    }
    result
}

pub unsafe extern "system" fn destroy_sampler_ycbcr_conversion(
    device: vk::Device,
    conversion: vk::SamplerYcbcrConversion,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_sampler_ycbcr_conversion,
        "vkDestroySamplerYcbcrConversion",
    ) else {
        return;
    };
    unsafe { destroy(device, conversion, allocator) };
    state::destroy_object_shared(ObjectKind::SamplerYcbcrConversion, handle_of(conversion));
}

pub unsafe extern "system" fn destroy_sampler(
    device: vk::Device,
    sampler: vk::Sampler,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_sampler)(device, sampler, allocator) };
    state::destroy_object_shared(ObjectKind::Sampler, handle_of(sampler));
}

pub unsafe extern "system" fn create_shader_module(
    device: vk::Device,
    create_info: *const vk::ShaderModuleCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    shader_module: *mut vk::ShaderModule,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result =
        unsafe { (next.create_shader_module)(device, create_info, allocator, shader_module) };
    if result != vk::Result::SUCCESS || shader_module.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let shader = translate::shader(unsafe { &*create_info });
    let code = shader.code.clone();
    let object = Object::Shader(shader);
    let id = state::register_object_shared(
        device,
        ObjectKind::Shader,
        handle_of(unsafe { *shader_module }),
        object,
        ResourceEntry::Other,
    );
    crate::layer::shaderaccess::note_shader_module(id, &code);
    result
}

pub unsafe extern "system" fn destroy_shader_module(
    device: vk::Device,
    shader_module: vk::ShaderModule,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_shader_module)(device, shader_module, allocator) };
    state::destroy_object_shared(ObjectKind::Shader, handle_of(shader_module));
}

pub unsafe extern "system" fn create_render_pass(
    device: vk::Device,
    create_info: *const vk::RenderPassCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    render_pass: *mut vk::RenderPass,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.create_render_pass)(device, create_info, allocator, render_pass) };
    if result != vk::Result::SUCCESS || render_pass.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let object = Object::RenderPass(translate::render_pass(unsafe { &*create_info }));
    register_render_pass(device, unsafe { *render_pass }, object);
    result
}

pub unsafe extern "system" fn create_render_pass2(
    device: vk::Device,
    create_info: *const vk::RenderPassCreateInfo2<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    render_pass: *mut vk::RenderPass,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(next_create) = next.create_render_pass2 else {
        return vk::Result::ERROR_FEATURE_NOT_PRESENT;
    };
    let result = unsafe { next_create(device, create_info, allocator, render_pass) };
    if result != vk::Result::SUCCESS || render_pass.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let object = Object::RenderPass(translate::render_pass2(unsafe { &*create_info }));
    register_render_pass(device, unsafe { *render_pass }, object);
    result
}

fn register_render_pass(device: vk::Device, render_pass: vk::RenderPass, object: Object) {
    let final_layouts = match &object {
        Object::RenderPass(pass) => pass
            .attachments
            .iter()
            .map(|attachment| AttachmentLayouts {
                color: attachment.final_layout,
                stencil: attachment.stencil_final_layout,
            })
            .collect(),
        _ => Vec::new(),
    };
    let id = state::register_object_shared(
        device,
        ObjectKind::RenderPass,
        handle_of(render_pass),
        object,
        ResourceEntry::Other,
    );
    state::tables()
        .render_pass_final_layouts
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id, final_layouts);
}

pub unsafe extern "system" fn destroy_render_pass(
    device: vk::Device,
    render_pass: vk::RenderPass,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_render_pass)(device, render_pass, allocator) };
    let handle = handle_of(render_pass);
    if let Some(id) = state::tables().handles().id(ObjectKind::RenderPass, handle) {
        state::tables()
            .render_pass_final_layouts
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&id);
    }
    state::destroy_object_shared(ObjectKind::RenderPass, handle);
}

pub unsafe extern "system" fn create_framebuffer(
    device: vk::Device,
    create_info: *const vk::FramebufferCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    framebuffer: *mut vk::Framebuffer,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    if create_info.is_null() || framebuffer.is_null() {
        return unsafe { (next.create_framebuffer)(device, create_info, allocator, framebuffer) };
    }
    let original = unsafe { &*create_info };
    if !state::tables().capturing() {
        return unsafe { (next.create_framebuffer)(device, create_info, allocator, framebuffer) };
    }
    let attachments = state::render_pass_attachments(original.render_pass);
    let contract = unsafe {
        crate::layer::ffi::chain_find::<vk::FramebufferAttachmentsCreateInfo<'_>>(
            original.p_next,
            vk::StructureType::FRAMEBUFFER_ATTACHMENTS_CREATE_INFO.as_raw(),
        )
    }
    .map(|contract| unsafe { &*contract });
    let images: &[vk::FramebufferAttachmentImageInfo<'_>] = match contract {
        Some(contract) if !contract.p_attachment_image_infos.is_null() => unsafe {
            std::slice::from_raw_parts(
                contract.p_attachment_image_infos,
                contract.attachment_image_info_count as usize,
            )
        },
        _ => &[],
    };
    let usages: Vec<(u32, u32)> = images
        .iter()
        .enumerate()
        .map(|(index, image)| {
            let usage = image.usage;
            let patched = attachments
                .get(index)
                .filter(|_| !transient_attachment(usage))
                .map(|(format, samples)| {
                    let wanted = usage | IMAGE_TRANSFER_USAGE;
                    if state::image_format_supports_shared(
                        device,
                        &attachment_image_info(image, *format, *samples, wanted),
                        wanted,
                    ) {
                        wanted
                    } else {
                        usage
                    }
                })
                .unwrap_or(usage);
            (usage.as_raw(), patched.as_raw())
        })
        .collect();
    let changed = usages.iter().any(|(before, after)| before != after);
    let patched_infos: Vec<vk::FramebufferAttachmentImageInfo<'_>> = images
        .iter()
        .enumerate()
        .map(|(index, image)| {
            let patched = vk::ImageUsageFlags::from_raw(usages[index].1);
            let view_formats = if image.p_view_formats.is_null() {
                &[][..]
            } else {
                unsafe {
                    std::slice::from_raw_parts(
                        image.p_view_formats,
                        image.view_format_count as usize,
                    )
                }
            };
            vk::FramebufferAttachmentImageInfo::default()
                .flags(image.flags)
                .usage(patched)
                .width(image.width)
                .height(image.height)
                .layer_count(image.layer_count)
                .view_formats(view_formats)
        })
        .collect();
    let mut patched_create = vk::FramebufferAttachmentsCreateInfo::default();
    if changed {
        patched_create =
            vk::FramebufferAttachmentsCreateInfo::default().attachment_image_infos(&patched_infos);
        patched_create.p_next = contract
            .map(|contract| contract.p_next)
            .unwrap_or(std::ptr::null());
    }
    let result = if changed {
        let mut info = *original;
        info.p_next = (&patched_create as *const vk::FramebufferAttachmentsCreateInfo<'_>)
            .cast::<std::ffi::c_void>();
        unsafe { (next.create_framebuffer)(device, &info, allocator, framebuffer) }
    } else {
        unsafe { (next.create_framebuffer)(device, create_info, allocator, framebuffer) }
    };
    if result != vk::Result::SUCCESS || framebuffer.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let usages: Vec<u32> = patched_infos
        .iter()
        .map(|image| image.usage.as_raw())
        .collect();
    let object = Object::Framebuffer(translate::framebuffer(
        original,
        if changed { Some(&usages) } else { None },
    ));
    let images = match &object {
        Object::Framebuffer(framebuffer) => framebuffer
            .attachments
            .iter()
            .map(|view| crate::layer::frame::image_of_view_shared(*view).unwrap_or(*view))
            .collect(),
        _ => Vec::new(),
    };
    let id = state::register_object_shared(
        device,
        ObjectKind::Framebuffer,
        handle_of(unsafe { *framebuffer }),
        object,
        ResourceEntry::Other,
    );
    state::tables()
        .framebuffer_images
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id, images);
    result
}

pub unsafe extern "system" fn destroy_framebuffer(
    device: vk::Device,
    framebuffer: vk::Framebuffer,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_framebuffer)(device, framebuffer, allocator) };
    let handle = handle_of(framebuffer);
    if let Some(id) = state::tables()
        .handles()
        .id(ObjectKind::Framebuffer, handle)
    {
        state::tables()
            .framebuffer_images
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&id);
    }
    state::destroy_object_shared(ObjectKind::Framebuffer, handle);
}

pub unsafe extern "system" fn create_descriptor_set_layout(
    device: vk::Device,
    create_info: *const vk::DescriptorSetLayoutCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    layout: *mut vk::DescriptorSetLayout,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result =
        unsafe { (next.create_descriptor_set_layout)(device, create_info, allocator, layout) };
    if result != vk::Result::SUCCESS || layout.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let mut object =
        Object::DescriptorSetLayout(translate::descriptor_set_layout(unsafe { &*create_info }));
    if let Object::DescriptorSetLayout(layout_object) = &mut object
        && unsafe { (*create_info).flags }
            .contains(vk::DescriptorSetLayoutCreateFlags::DESCRIPTOR_BUFFER_EXT)
    {
        layout_object.descriptor_buffer =
            descriptor_buffer_layout(&next, device, unsafe { *layout }, layout_object);
    }
    state::register_object_shared(
        device,
        ObjectKind::DescriptorSetLayout,
        handle_of(unsafe { *layout }),
        object,
        ResourceEntry::Other,
    );
    result
}

fn descriptor_buffer_layout(
    next: &crate::layer::ffi::DeviceNext,
    device: vk::Device,
    layout: vk::DescriptorSetLayout,
    object: &DescriptorSetLayout,
) -> Option<DescriptorBufferLayout> {
    let size_query = next.get_descriptor_set_layout_size?;
    let offset_query = next.get_descriptor_set_layout_binding_offset?;
    let mut size = 0u64;
    unsafe { size_query(device, layout, &mut size) };
    let mut binding_offsets = Vec::with_capacity(object.bindings.len());
    for binding in &object.bindings {
        let mut offset = 0u64;
        unsafe { offset_query(device, layout, binding.binding, &mut offset) };
        binding_offsets.push(offset);
    }
    Some(DescriptorBufferLayout {
        size,
        binding_offsets,
    })
}

pub unsafe extern "system" fn get_descriptor_set_layout_size(
    device: vk::Device,
    layout: vk::DescriptorSetLayout,
    size: *mut vk::DeviceSize,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(query) = state::next_function(
        next.get_descriptor_set_layout_size,
        "vkGetDescriptorSetLayoutSizeEXT",
    ) else {
        return;
    };
    unsafe { query(device, layout, size) };
}

pub unsafe extern "system" fn get_descriptor_set_layout_binding_offset(
    device: vk::Device,
    layout: vk::DescriptorSetLayout,
    binding: u32,
    offset: *mut vk::DeviceSize,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(query) = state::next_function(
        next.get_descriptor_set_layout_binding_offset,
        "vkGetDescriptorSetLayoutBindingOffsetEXT",
    ) else {
        return;
    };
    unsafe { query(device, layout, binding, offset) };
}

pub unsafe extern "system" fn get_descriptor(
    device: vk::Device,
    info: *const vk::DescriptorGetInfoEXT<'_>,
    data_size: usize,
    descriptor: *mut std::ffi::c_void,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(query) = state::next_function(next.get_descriptor, "vkGetDescriptorEXT") else {
        return;
    };
    unsafe { query(device, info, data_size, descriptor) };
    if info.is_null() || descriptor.is_null() {
        return;
    }
    let info = unsafe { &*info };
    let Some((kind, content)) = descriptor_get_info(info) else {
        return;
    };
    state::record_descriptor_write_shared(descriptor as usize, data_size as u64, kind, content);
}

#[repr(C)]
struct DeviceAddressRangeRaw {
    address: u64,
    size: u64,
}

#[repr(C)]
struct ResourceDescriptorInfoRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    descriptor_type: i32,
    data: *const DeviceAddressRangeRaw,
}

#[repr(C)]
struct TexelBufferDescriptorInfoRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    format: i32,
    address_range: DeviceAddressRangeRaw,
}

#[repr(C)]
struct ImageDescriptorInfoRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    view: *const std::ffi::c_void,
    layout: i32,
}

#[repr(C)]
struct StructureHeader {
    s_type: i32,
    p_next: *const std::ffi::c_void,
}

#[repr(C)]
struct ImageViewUsageCreateInfoRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    usage: u32,
}

#[repr(C)]
struct ImageViewMinLodCreateInfoRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    min_lod: f32,
}

#[repr(C)]
struct ImageViewSlicedCreateInfoRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    slice_offset: u32,
    slice_count: u32,
}

#[repr(C)]
struct SamplerYcbcrConversionInfoRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    conversion: vk::SamplerYcbcrConversion,
}

#[repr(C)]
struct ImageViewAstcDecodeModeRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    decode_mode: i32,
}

#[repr(C)]
struct Offset2D {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Extent2D {
    width: u32,
    height: u32,
}

#[repr(C)]
struct ImageViewSampleWeightCreateInfoRaw {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    filter_center: Offset2D,
    filter_size: Extent2D,
    num_phases: u32,
}

const RESOURCE_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_002;
const TEXEL_BUFFER_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_000;
const IMAGE_DESCRIPTOR_INFO_EXT: i32 = 1_000_135_001;
const SAMPLE_WEIGHT_IMAGE_QCOM: u32 = 1_000_440_000;
const BLOCK_MATCH_IMAGE_QCOM: u32 = 1_000_440_001;
const ACCELERATION_STRUCTURE_NV: u32 = 1_000_165_000;
const PARTITIONED_ACCELERATION_STRUCTURE_NV: u32 = 1_000_570_000;
const IMAGE_VIEW_USAGE_CREATE_INFO: i32 = 1_000_117_002;
const IMAGE_VIEW_MIN_LOD_CREATE_INFO: i32 = 1_000_391_001;
const IMAGE_VIEW_SLICED_CREATE_INFO: i32 = 1_000_418_001;
const SAMPLER_YCBCR_CONVERSION_INFO: i32 = 1_000_156_001;
const IMAGE_VIEW_ASTC_DECODE_MODE: i32 = 1_000_067_000;
const IMAGE_VIEW_SAMPLE_WEIGHT_CREATE_INFO: i32 = 1_000_440_002;

#[derive(Debug, PartialEq, Eq)]
struct ImageViewChain {
    usage: u32,
    min_lod: Option<u32>,
    slice: Option<(u32, u32)>,
    ycbcr: Option<usize>,
    astc: Option<u32>,
    sample_weight: Option<(i32, i32, u32, u32, u32)>,
}

unsafe fn image_view_chain(mut next: *const std::ffi::c_void) -> Option<ImageViewChain> {
    let mut usage = 0u32;
    let mut min_lod = None;
    let mut slice = None;
    let mut ycbcr = None;
    let mut astc = None;
    let mut sample_weight = None;
    while !next.is_null() {
        let header = unsafe { &*(next as *const StructureHeader) };
        match header.s_type {
            IMAGE_VIEW_USAGE_CREATE_INFO => {
                let info = unsafe { &*(next as *const ImageViewUsageCreateInfoRaw) };
                if usage != 0 {
                    return None;
                }
                usage = info.usage;
            }
            IMAGE_VIEW_MIN_LOD_CREATE_INFO => {
                let info = unsafe { &*(next as *const ImageViewMinLodCreateInfoRaw) };
                if min_lod.is_some() {
                    return None;
                }
                min_lod = Some(info.min_lod.to_bits());
            }
            IMAGE_VIEW_SLICED_CREATE_INFO => {
                let info = unsafe { &*(next as *const ImageViewSlicedCreateInfoRaw) };
                if slice.is_some() {
                    return None;
                }
                slice = Some((info.slice_offset, info.slice_count));
            }
            SAMPLER_YCBCR_CONVERSION_INFO => {
                let info = unsafe { &*(next as *const SamplerYcbcrConversionInfoRaw) };
                if ycbcr.is_some() {
                    return None;
                }
                ycbcr = Some(info.conversion.as_raw() as usize);
            }
            IMAGE_VIEW_ASTC_DECODE_MODE => {
                let info = unsafe { &*(next as *const ImageViewAstcDecodeModeRaw) };
                if astc.is_some() {
                    return None;
                }
                astc = Some(info.decode_mode as u32);
            }
            IMAGE_VIEW_SAMPLE_WEIGHT_CREATE_INFO => {
                let info = unsafe { &*(next as *const ImageViewSampleWeightCreateInfoRaw) };
                if sample_weight.is_some() {
                    return None;
                }
                sample_weight = Some((
                    info.filter_center.x,
                    info.filter_center.y,
                    info.filter_size.width,
                    info.filter_size.height,
                    info.num_phases,
                ));
            }
            _ => return None,
        }
        next = header.p_next;
    }
    Some(ImageViewChain {
        usage,
        min_lod,
        slice,
        ycbcr,
        astc,
        sample_weight,
    })
}

unsafe fn capture_resource_descriptors(
    count: u32,
    resources: *const std::ffi::c_void,
    descriptors: *const std::ffi::c_void,
) -> Result<(), String> {
    if !tables().capturing() || count == 0 {
        return Ok(());
    }
    if resources.is_null() || descriptors.is_null() {
        return Err(
            "vkWriteResourceDescriptorsEXT passed a null array with a non zero count".to_owned(),
        );
    }
    let resources = unsafe {
        std::slice::from_raw_parts(
            resources as *const ResourceDescriptorInfoRaw,
            count as usize,
        )
    };
    let descriptors = unsafe {
        std::slice::from_raw_parts(
            descriptors as *const crate::layer::command::HostAddressRange,
            count as usize,
        )
    };
    let mut targets = Vec::with_capacity(count as usize);
    for resource in resources {
        if resource.s_type != RESOURCE_DESCRIPTOR_INFO_EXT {
            return Err(format!(
                "resource descriptor structure type {} is not VkResourceDescriptorInfoEXT",
                resource.s_type
            ));
        }
        let raw_type = resource.descriptor_type as u32;
        let kind = vk::DescriptorType::from_raw(resource.descriptor_type);
        let tensor = raw_type == godray_model::vulkan::tensor::DESCRIPTOR_TYPE_TENSOR_ARM as u32;
        let partitioned = raw_type == PARTITIONED_ACCELERATION_STRUCTURE_NV;
        let qcom_image = matches!(raw_type, SAMPLE_WEIGHT_IMAGE_QCOM | BLOCK_MATCH_IMAGE_QCOM);
        let image = matches!(
            kind,
            vk::DescriptorType::SAMPLED_IMAGE
                | vk::DescriptorType::STORAGE_IMAGE
                | vk::DescriptorType::INPUT_ATTACHMENT
        ) || qcom_image;
        let buffer = matches!(
            kind,
            vk::DescriptorType::STORAGE_BUFFER
                | vk::DescriptorType::UNIFORM_BUFFER
                | vk::DescriptorType::UNIFORM_TEXEL_BUFFER
                | vk::DescriptorType::STORAGE_TEXEL_BUFFER
        ) || partitioned;
        let acceleration = kind == vk::DescriptorType::ACCELERATION_STRUCTURE_KHR;
        let acceleration_nv = raw_type == ACCELERATION_STRUCTURE_NV;
        if !(acceleration || acceleration_nv || image || buffer || tensor) {
            let name = godray_model::vulkan::names::descriptor_type(raw_type).unwrap_or("unknown");
            return Err(format!(
                "descriptor type {} ({name}) is not supported in resource heaps",
                resource.descriptor_type
            ));
        }
        if resource.data.is_null() {
            return Err(format!(
                "descriptor type {} carries no descriptor data",
                resource.descriptor_type
            ));
        }
        if acceleration_nv {
            let range = unsafe { &*resource.data };
            let Some(structure) = state::nv_acceleration_structure_at_handle(range.address) else {
                return Err(format!(
                    "nv acceleration structure descriptor handle 0x{:x} does not belong to a captured acceleration structure",
                    range.address
                ));
            };
            targets.push(ResourceDescriptor::AccelerationStructureNv {
                structure,
                descriptor_type: raw_type,
                size: range.size,
            });
            continue;
        }
        if acceleration {
            let range = unsafe { &*resource.data };
            let Some(structure) = state::acceleration_structure_at_address(range.address) else {
                return Err(format!(
                    "acceleration structure descriptor address 0x{:x} does not belong to a captured acceleration structure",
                    range.address
                ));
            };
            targets.push(ResourceDescriptor::AccelerationStructure {
                structure,
                descriptor_type: raw_type,
                size: range.size,
            });
            continue;
        }
        if tensor {
            let info = unsafe {
                &*(resource.data as *const godray_model::vulkan::tensor::TensorViewCreateInfoArm)
            };
            if info.s_type
                != godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_VIEW_CREATE_INFO_ARM
                || !info.p_next.is_null()
            {
                return Err("tensor descriptor carries an unsupported structure chain".to_owned());
            }
            let tensor = state::object_id_of(ObjectKind::Tensor, info.tensor as usize);
            if tensor.is_none() {
                return Err("tensor descriptor references an untracked tensor".to_owned());
            }
            targets.push(ResourceDescriptor::Tensor {
                tensor,
                descriptor_type: raw_type,
                flags: info.flags,
                format: info.format as u32,
            });
            continue;
        }
        if image {
            let info = unsafe { &*(resource.data as *const ImageDescriptorInfoRaw) };
            if info.s_type != IMAGE_DESCRIPTOR_INFO_EXT || info.view.is_null() {
                return Err("image descriptor carries no image view create info".to_owned());
            }
            let view = unsafe { &*(info.view as *const vk::ImageViewCreateInfo<'_>) };
            let Some(chain) = (unsafe { image_view_chain(view.p_next) }) else {
                return Err(
                    "image descriptor view carries an unsupported structure chain".to_owned(),
                );
            };
            let (usage, min_lod, slice) = (chain.usage, chain.min_lod, chain.slice);
            let ycbcr_conversion = match chain.ycbcr {
                Some(handle) => {
                    let conversion =
                        state::object_id_of(ObjectKind::SamplerYcbcrConversion, handle);
                    if conversion == ObjectId::NONE {
                        return Err(
                            "image descriptor references an untracked YCbCr conversion".to_owned()
                        );
                    }
                    Some(conversion)
                }
                None => None,
            };
            let image = state::object_id_of(ObjectKind::Image, handle_of(view.image));
            if image == ObjectId::NONE {
                return Err("image descriptor references an untracked image".to_owned());
            }
            targets.push(ResourceDescriptor::Image {
                image,
                descriptor_type: resource.descriptor_type as u32,
                flags: view.flags.as_raw(),
                view_type: view.view_type.as_raw() as u32,
                format: view.format.as_raw() as u32,
                components: [
                    view.components.r.as_raw(),
                    view.components.g.as_raw(),
                    view.components.b.as_raw(),
                    view.components.a.as_raw(),
                ],
                subresource: crate::layer::emit::subresource_range(&view.subresource_range),
                usage,
                min_lod,
                slice,
                ycbcr_conversion,
                astc_decode: chain.astc,
                sample_weight: chain.sample_weight,
                layout: info.layout as u32,
            });
            continue;
        }
        let (range, format) = if partitioned {
            (unsafe { &*resource.data }, 0)
        } else {
            match kind {
                vk::DescriptorType::STORAGE_BUFFER | vk::DescriptorType::UNIFORM_BUFFER => {
                    (unsafe { &*resource.data }, 0)
                }
                vk::DescriptorType::UNIFORM_TEXEL_BUFFER
                | vk::DescriptorType::STORAGE_TEXEL_BUFFER => {
                    let info = unsafe { &*(resource.data as *const TexelBufferDescriptorInfoRaw) };
                    if info.s_type != TEXEL_BUFFER_DESCRIPTOR_INFO_EXT {
                        return Err(
                            "texel buffer descriptor carries an unexpected structure".to_owned()
                        );
                    }
                    (&info.address_range, info.format as u32)
                }
                _ => unreachable!("descriptor type support was checked above"),
            }
        };
        let Some((buffer, offset)) = state::buffer_span_at_address(range.address, range.size)
        else {
            return Err(format!(
                "descriptor address range 0x{:x}+0x{:x} does not belong to a captured buffer",
                range.address, range.size
            ));
        };
        targets.push(ResourceDescriptor::Buffer {
            buffer,
            offset,
            size: range.size,
            descriptor_type: resource.descriptor_type as u32,
            format,
        });
    }
    let mut ranges = Vec::with_capacity(descriptors.len());
    for range in descriptors {
        if range.address.is_null() || range.size == 0 {
            return Err("descriptor host address range is null or empty".to_owned());
        }
        let Some((memory, offset)) =
            state::memory_at_pointer(range.address as usize, range.size as u64)
        else {
            return Err("descriptor host address range lies outside captured memory".to_owned());
        };
        let owners = state::memory_buffer_owners(memory);
        if owners.is_empty() {
            return Err("descriptor host address range has no captured buffer owner".to_owned());
        }
        for owner in owners {
            state::reference_resource(owner);
        }
        ranges.push(HostDescriptorRange {
            memory,
            offset,
            size: range.size as u64,
        });
    }
    for target in &targets {
        let resource = match target {
            ResourceDescriptor::Buffer { buffer, .. } => *buffer,
            ResourceDescriptor::Image { image, .. } => *image,
            ResourceDescriptor::AccelerationStructure { structure, .. }
            | ResourceDescriptor::AccelerationStructureNv { structure, .. } => *structure,
            ResourceDescriptor::Tensor { tensor, .. } => *tensor,
        };
        state::note_host_descriptor_resource(resource);
    }
    state::record_host_descriptor(HostDescriptorWrite {
        sequence: 0,
        frame_index: 0,
        resources: targets,
        samplers: Vec::new(),
        ranges,
    });
    Ok(())
}

unsafe fn capture_sampler_descriptors(
    count: u32,
    samplers: *const std::ffi::c_void,
    descriptors: *const std::ffi::c_void,
) -> Result<(), String> {
    if !tables().capturing() || count == 0 {
        return Ok(());
    }
    if samplers.is_null() || descriptors.is_null() {
        return Err(
            "vkWriteSamplerDescriptorsEXT passed a null array with a non zero count".to_owned(),
        );
    }
    let samplers = unsafe {
        std::slice::from_raw_parts(
            samplers as *const vk::SamplerCreateInfo<'static>,
            count as usize,
        )
    };
    let descriptors = unsafe {
        std::slice::from_raw_parts(
            descriptors as *const crate::layer::command::HostAddressRange,
            count as usize,
        )
    };
    let mut models = Vec::with_capacity(count as usize);
    let mut ranges = Vec::with_capacity(count as usize);
    for (info, range) in samplers.iter().zip(descriptors.iter()) {
        if range.address.is_null() || range.size == 0 {
            return Err("sampler descriptor host address range is null or empty".to_owned());
        }
        let Some((memory, offset)) =
            state::memory_at_pointer(range.address as usize, range.size as u64)
        else {
            return Err(
                "sampler descriptor host address range lies outside captured memory".to_owned(),
            );
        };
        let owners = state::memory_buffer_owners(memory);
        if owners.is_empty() {
            return Err(
                "sampler descriptor host address range has no captured buffer owner".to_owned(),
            );
        }
        for owner in owners {
            state::reference_resource(owner);
        }
        models.push(translate::sampler(info));
        ranges.push(HostDescriptorRange {
            memory,
            offset,
            size: range.size as u64,
        });
    }
    state::record_host_descriptor(HostDescriptorWrite {
        sequence: 0,
        frame_index: 0,
        resources: Vec::new(),
        samplers: models,
        ranges,
    });
    Ok(())
}

pub unsafe extern "system" fn write_resource_descriptors(
    device: vk::Device,
    count: u32,
    resources: *const std::ffi::c_void,
    descriptors: *const std::ffi::c_void,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(write) = state::next_function(
        next.write_resource_descriptors,
        "vkWriteResourceDescriptorsEXT",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { write(device, count, resources, descriptors) };
    if result == vk::Result::SUCCESS
        && let Err(reason) = unsafe { capture_resource_descriptors(count, resources, descriptors) }
    {
        let ranges = unsafe { crate::layer::command::host_ranges_detail(count, descriptors) };
        let detail = match ranges {
            Some(ranges) => format!(
                " ({reason}; {})",
                ranges.trim_start_matches(' ').trim_end_matches(')')
            ),
            None => format!(" ({reason})"),
        };
        crate::layer::capability::audit_descriptor_heap_command_detail(
            "vkWriteResourceDescriptorsEXT",
            Some(detail),
        );
    }
    result
}

pub unsafe extern "system" fn write_sampler_descriptors(
    device: vk::Device,
    count: u32,
    samplers: *const std::ffi::c_void,
    descriptors: *const std::ffi::c_void,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(write) = state::next_function(
        next.write_sampler_descriptors,
        "vkWriteSamplerDescriptorsEXT",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { write(device, count, samplers, descriptors) };
    if result == vk::Result::SUCCESS
        && let Err(reason) = unsafe { capture_sampler_descriptors(count, samplers, descriptors) }
    {
        let ranges = unsafe { crate::layer::command::host_ranges_detail(count, descriptors) };
        let detail = match ranges {
            Some(ranges) => format!(
                " ({reason}; {})",
                ranges.trim_start_matches(' ').trim_end_matches(')')
            ),
            None => format!(" ({reason})"),
        };
        crate::layer::capability::audit_descriptor_heap_command_detail(
            "vkWriteSamplerDescriptorsEXT",
            Some(detail),
        );
    }
    result
}

fn capture_device_index(device: vk::Device, function: &str) -> Option<u32> {
    let index = state::device_index_of_handle(device.as_raw() as usize);
    if index.is_none() {
        state::blocker_now(format!(
            "{function} was called on a device the capture does not know, so its custom border color timeline cannot be replayed"
        ));
    }
    index
}

pub unsafe extern "system" fn register_custom_border_color(
    device: vk::Device,
    border_color: *const vk::SamplerCustomBorderColorCreateInfoEXT<'static>,
    request_index: vk::Bool32,
    index: *mut u32,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(register) = state::next_function(
        next.register_custom_border_color,
        "vkRegisterCustomBorderColorEXT",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { register(device, border_color, request_index, index) };
    if result == vk::Result::SUCCESS
        && !border_color.is_null()
        && !index.is_null()
        && state::tables().capturing()
        && let Some(device) = capture_device_index(device, "vkRegisterCustomBorderColorEXT")
    {
        let color = translate::sampler_custom_border_color(unsafe { &*border_color });
        let registered = unsafe { *index };
        state::record_custom_border_color(CustomBorderColorEvent {
            sequence: 0,
            frame_index: 0,
            device,
            op: CustomBorderColorOp::Register {
                index: registered,
                color,
            },
        });
    }
    result
}

pub unsafe extern "system" fn unregister_custom_border_color(device: vk::Device, index: u32) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(unregister) = state::next_function(
        next.unregister_custom_border_color,
        "vkUnregisterCustomBorderColorEXT",
    ) else {
        return;
    };
    unsafe { unregister(device, index) };
    if state::tables().capturing()
        && let Some(device) = capture_device_index(device, "vkUnregisterCustomBorderColorEXT")
    {
        state::record_custom_border_color(CustomBorderColorEvent {
            sequence: 0,
            frame_index: 0,
            device,
            op: CustomBorderColorOp::Unregister { index },
        });
    }
}

fn descriptor_buffer_content(
    address: u64,
    range: u64,
    format: u32,
    texel: bool,
) -> DescriptorContent {
    let Some((buffer, offset)) = state::buffer_at_address(address) else {
        if address != 0 {
            state::warning_now(format!(
                "a descriptor buffer write names device address {address:#x}, which belongs to no captured buffer"
            ));
        }
        return DescriptorContent::Unused;
    };
    if texel {
        DescriptorContent::TexelBufferRange {
            buffer,
            offset,
            size: range,
            format,
        }
    } else {
        DescriptorContent::Buffer {
            buffer,
            offset,
            size: range,
        }
    }
}

fn descriptor_get_info(
    info: &vk::DescriptorGetInfoEXT<'_>,
) -> Option<(DescriptorKind, DescriptorContent)> {
    if info.ty.as_raw() == godray_model::vulkan::tensor::DESCRIPTOR_TYPE_TENSOR_ARM {
        let pointer = unsafe {
            crate::layer::ffi::chain_find::<godray_model::vulkan::tensor::DescriptorGetTensorInfoArm>(
                info.p_next,
                godray_model::vulkan::tensor::STRUCTURE_TYPE_DESCRIPTOR_GET_TENSOR_INFO_ARM,
            )
        }?;
        let view = unsafe { (*pointer).tensor_view };
        let kind = DescriptorKind::from_vulkan(info.ty.as_raw() as u32)?;
        return Some((
            kind,
            DescriptorContent::Tensor {
                view: if view == 0 {
                    godray_core::ObjectId::NONE
                } else {
                    state::object_id_of(ObjectKind::TensorView, view as usize)
                },
            },
        ));
    }
    let content = unsafe {
        match info.ty {
            vk::DescriptorType::SAMPLER => {
                let pointer = info.data.p_sampler;
                if pointer.is_null() {
                    return None;
                }
                let sampler = *pointer;
                if sampler.is_null() {
                    return None;
                }
                let sampler = state::object_id_of(ObjectKind::Sampler, handle_of(sampler));
                DescriptorContent::Image {
                    view: godray_core::ObjectId::NONE,
                    sampler: Some(sampler),
                    layout: 0,
                }
            }
            vk::DescriptorType::COMBINED_IMAGE_SAMPLER
            | vk::DescriptorType::SAMPLED_IMAGE
            | vk::DescriptorType::STORAGE_IMAGE
            | vk::DescriptorType::INPUT_ATTACHMENT => {
                let pointer = match info.ty {
                    vk::DescriptorType::COMBINED_IMAGE_SAMPLER => {
                        info.data.p_combined_image_sampler
                    }
                    vk::DescriptorType::SAMPLED_IMAGE => info.data.p_sampled_image,
                    vk::DescriptorType::STORAGE_IMAGE => info.data.p_storage_image,
                    _ => info.data.p_input_attachment_image,
                };
                if pointer.is_null() {
                    return None;
                }
                let image = &*pointer;
                let view = state::object_id_of(ObjectKind::ImageView, handle_of(image.image_view));
                let sampler = if image.sampler.is_null() {
                    None
                } else {
                    Some(state::object_id_of(
                        ObjectKind::Sampler,
                        handle_of(image.sampler),
                    ))
                };
                DescriptorContent::Image {
                    view,
                    sampler,
                    layout: image.image_layout.as_raw() as u32,
                }
            }
            vk::DescriptorType::UNIFORM_BUFFER | vk::DescriptorType::STORAGE_BUFFER => {
                let pointer = if info.ty == vk::DescriptorType::UNIFORM_BUFFER {
                    info.data.p_uniform_buffer
                } else {
                    info.data.p_storage_buffer
                };
                if pointer.is_null() {
                    return None;
                }
                let address = *pointer;
                descriptor_buffer_content(address.address, address.range, 0, false)
            }
            vk::DescriptorType::UNIFORM_TEXEL_BUFFER | vk::DescriptorType::STORAGE_TEXEL_BUFFER => {
                let pointer = if info.ty == vk::DescriptorType::UNIFORM_TEXEL_BUFFER {
                    info.data.p_uniform_texel_buffer
                } else {
                    info.data.p_storage_texel_buffer
                };
                if pointer.is_null() {
                    return None;
                }
                let address = *pointer;
                descriptor_buffer_content(
                    address.address,
                    address.range,
                    address.format.as_raw() as u32,
                    true,
                )
            }
            vk::DescriptorType::ACCELERATION_STRUCTURE_KHR => {
                let address = info.data.acceleration_structure;
                let structure = if address == 0 {
                    godray_core::ObjectId::NONE
                } else {
                    match state::acceleration_structure_at_address(address) {
                        Some(structure) => structure,
                        None => {
                            state::warning_now(format!(
                                "a descriptor buffer write names acceleration structure address {address:#x}, which belongs to no captured structure"
                            ));
                            return None;
                        }
                    }
                };
                DescriptorContent::AccelerationStructure {
                    acceleration_structure: structure,
                }
            }
            other => {
                state::warning_now(format!(
                    "descriptor buffer write of type {} is not captured",
                    other.as_raw()
                ));
                return None;
            }
        }
    };
    let kind = DescriptorKind::from_vulkan(info.ty.as_raw() as u32)?;
    Some((kind, content))
}

pub unsafe extern "system" fn destroy_descriptor_set_layout(
    device: vk::Device,
    layout: vk::DescriptorSetLayout,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_descriptor_set_layout)(device, layout, allocator) };
    state::destroy_object_shared(ObjectKind::DescriptorSetLayout, handle_of(layout));
}

pub unsafe extern "system" fn create_pipeline_layout(
    device: vk::Device,
    create_info: *const vk::PipelineLayoutCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    layout: *mut vk::PipelineLayout,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.create_pipeline_layout)(device, create_info, allocator, layout) };
    if result != vk::Result::SUCCESS || layout.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let object = Object::PipelineLayout(translate::pipeline_layout(unsafe { &*create_info }));
    state::register_object_shared(
        device,
        ObjectKind::PipelineLayout,
        handle_of(unsafe { *layout }),
        object,
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_pipeline_layout(
    device: vk::Device,
    layout: vk::PipelineLayout,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_pipeline_layout)(device, layout, allocator) };
    state::destroy_object_shared(ObjectKind::PipelineLayout, handle_of(layout));
}

pub unsafe extern "system" fn create_graphics_pipelines(
    device: vk::Device,
    pipeline_cache: vk::PipelineCache,
    count: u32,
    create_infos: *const vk::GraphicsPipelineCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    pipelines: *mut vk::Pipeline,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe {
        (next.create_graphics_pipelines)(
            device,
            pipeline_cache,
            count,
            create_infos,
            allocator,
            pipelines,
        )
    };
    if pipelines.is_null() || create_infos.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let infos = unsafe { std::slice::from_raw_parts(create_infos, count as usize) };
    let created = unsafe { std::slice::from_raw_parts(pipelines, count as usize) };
    for (info, pipeline) in infos.iter().zip(created.iter()) {
        if pipeline.is_null() {
            continue;
        }
        let object = Object::GraphicsPipeline(Box::new(translate::graphics_pipeline(info, device)));
        state::register_object_shared(
            device,
            ObjectKind::GraphicsPipeline,
            handle_of(*pipeline),
            object,
            ResourceEntry::Other,
        );
    }
    result
}

pub unsafe extern "system" fn create_compute_pipelines(
    device: vk::Device,
    pipeline_cache: vk::PipelineCache,
    count: u32,
    create_infos: *const vk::ComputePipelineCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    pipelines: *mut vk::Pipeline,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe {
        (next.create_compute_pipelines)(
            device,
            pipeline_cache,
            count,
            create_infos,
            allocator,
            pipelines,
        )
    };
    if pipelines.is_null() || create_infos.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let infos = unsafe { std::slice::from_raw_parts(create_infos, count as usize) };
    let created = unsafe { std::slice::from_raw_parts(pipelines, count as usize) };
    for (info, pipeline) in infos.iter().zip(created.iter()) {
        if pipeline.is_null() {
            continue;
        }
        let object = Object::ComputePipeline(translate::compute_pipeline(info, device));
        state::register_object_shared(
            device,
            ObjectKind::ComputePipeline,
            handle_of(*pipeline),
            object,
            ResourceEntry::Other,
        );
    }
    result
}

pub unsafe extern "system" fn create_execution_graph_pipelines(
    device: vk::Device,
    pipeline_cache: vk::PipelineCache,
    count: u32,
    create_infos: *const godray_model::vulkan::execution_graph::ExecutionGraphPipelineCreateInfoAmdx,
    allocator: *const vk::AllocationCallbacks<'_>,
    pipelines: *mut vk::Pipeline,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_execution_graph_pipelines_amdx,
        "vkCreateExecutionGraphPipelinesAMDX",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe {
        create(
            device,
            pipeline_cache,
            count,
            create_infos,
            allocator,
            pipelines,
        )
    };
    if pipelines.is_null() || create_infos.is_null() || count == 0 || !state::tables().capturing() {
        return result;
    }
    let infos = unsafe { std::slice::from_raw_parts(create_infos, count as usize) };
    let created = unsafe { std::slice::from_raw_parts(pipelines, count as usize) };
    for (index, (info, pipeline)) in infos.iter().zip(created.iter()).enumerate() {
        if pipeline.as_raw() == 0 {
            continue;
        }
        let mut model = translate::execution_graph_pipeline(info, device);
        if info.flags & vk::PipelineCreateFlags::DERIVATIVE.as_raw() != 0 {
            let base = if info.base_pipeline_handle != 0 {
                state::object_id_of(
                    ObjectKind::ExecutionGraphPipeline,
                    info.base_pipeline_handle as usize,
                )
            } else if info.base_pipeline_index >= 0 {
                let Ok(base_index) = usize::try_from(info.base_pipeline_index) else {
                    state::blocker_now(
                        "vkCreateExecutionGraphPipelinesAMDX derived from a negative base pipeline index"
                            .to_owned(),
                    );
                    continue;
                };
                if base_index >= index {
                    state::blocker_now(
                        "vkCreateExecutionGraphPipelinesAMDX derived from a base pipeline index that does not precede the derived pipeline"
                            .to_owned(),
                    );
                    continue;
                }
                let base_handle = created[base_index];
                if base_handle.as_raw() == 0 {
                    state::blocker_now(
                        "vkCreateExecutionGraphPipelinesAMDX derived from a base pipeline that creation did not produce"
                            .to_owned(),
                    );
                    continue;
                }
                state::object_id_of(ObjectKind::ExecutionGraphPipeline, handle_of(base_handle))
            } else {
                state::blocker_now(
                    "vkCreateExecutionGraphPipelinesAMDX requested a derivative pipeline without naming a base pipeline"
                        .to_owned(),
                );
                continue;
            };
            if base.is_none() {
                continue;
            }
            model.base_pipeline = Some(base);
        }
        let object = Object::ExecutionGraphPipeline(Box::new(model));
        state::register_object_shared(
            device,
            ObjectKind::ExecutionGraphPipeline,
            handle_of(*pipeline),
            object,
            ResourceEntry::Other,
        );
    }
    result
}

pub unsafe extern "system" fn get_execution_graph_pipeline_node_index(
    device: vk::Device,
    pipeline: vk::Pipeline,
    node_info: *const godray_model::vulkan::execution_graph::PipelineShaderStageNodeCreateInfoAmdx,
    node_index: *mut u32,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(query) = state::next_function(
        next.get_execution_graph_pipeline_node_index_amdx,
        "vkGetExecutionGraphPipelineNodeIndexAMDX",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { query(device, pipeline, node_info, node_index) };
    if result != vk::Result::SUCCESS
        || node_info.is_null()
        || node_index.is_null()
        || !state::tables().capturing()
    {
        return result;
    }
    let info = unsafe { &*node_info };
    let id = state::object_id_of(ObjectKind::ExecutionGraphPipeline, handle_of(pipeline));
    if id.is_none() {
        return result;
    }
    if info.s_type
        != godray_model::vulkan::execution_graph::STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_NODE_CREATE_INFO_AMDX
    {
        state::blocker_now(format!(
            "vkGetExecutionGraphPipelineNodeIndexAMDX queried node info with structure type {}",
            info.s_type
        ));
        return result;
    }
    if info.p_name.is_null() {
        state::blocker_now(
            "vkGetExecutionGraphPipelineNodeIndexAMDX queried a node without a name, which godray cannot record for replay"
                .to_owned(),
        );
        return result;
    }
    let name = match unsafe { std::ffi::CStr::from_ptr(info.p_name) }.to_str() {
        Ok(name) => name.to_owned(),
        Err(_) => {
            state::blocker_now(
                "vkGetExecutionGraphPipelineNodeIndexAMDX queried a node name that is not UTF-8"
                    .to_owned(),
            );
            return result;
        }
    };
    let index = unsafe { *node_index };
    state::update_object_shared(id, |object| {
        if let Object::ExecutionGraphPipeline(pipeline) = object {
            pipeline.record_node(godray_model::vulkan::ExecutionGraphNode {
                node_index: index,
                name,
                index: info.index,
            });
        }
    });
    result
}

pub unsafe extern "system" fn destroy_pipeline(
    device: vk::Device,
    pipeline: vk::Pipeline,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_pipeline)(device, pipeline, allocator) };
    let handle = handle_of(pipeline);
    let kind = state::pipeline_kind_shared(handle).unwrap_or(ObjectKind::GraphicsPipeline);
    state::destroy_object_shared(kind, handle);
}

pub unsafe extern "system" fn allocate_descriptor_sets(
    device: vk::Device,
    allocate_info: *const vk::DescriptorSetAllocateInfo<'_>,
    descriptor_sets: *mut vk::DescriptorSet,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.allocate_descriptor_sets)(device, allocate_info, descriptor_sets) };
    if result != vk::Result::SUCCESS || descriptor_sets.is_null() || allocate_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*allocate_info };
    if info.p_set_layouts.is_null() {
        return result;
    }
    let layouts = unsafe {
        std::slice::from_raw_parts(info.p_set_layouts, info.descriptor_set_count as usize)
    };
    let created =
        unsafe { std::slice::from_raw_parts(descriptor_sets, info.descriptor_set_count as usize) };
    let pool = handle_of(info.descriptor_pool);
    let counts = crate::layer::translate::variable_descriptor_counts(info);
    for (index, (layout, set)) in layouts.iter().zip(created.iter()).enumerate() {
        let layout_id = state::object_id_of(ObjectKind::DescriptorSetLayout, handle_of(*layout));
        let Some(binding_counts) =
            state::layout_binding_counts(layout_id, counts.get(index).copied())
        else {
            state::blocker_now(format!(
                "descriptor set from layout #{layout_id} is allocated from a layout the capture no longer holds, so its descriptor counts are unknown"
            ));
            continue;
        };
        let id = state::register_object_shared(
            device,
            ObjectKind::DescriptorSet,
            handle_of(*set),
            Object::DescriptorSet(DescriptorSet {
                layout: layout_id,
                counts: binding_counts,
            }),
            ResourceEntry::Other,
        );
        state::register_descriptor_set_shared(id, pool);
    }
    result
}

pub unsafe extern "system" fn free_descriptor_sets(
    device: vk::Device,
    pool: vk::DescriptorPool,
    count: u32,
    descriptor_sets: *const vk::DescriptorSet,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.free_descriptor_sets)(device, pool, count, descriptor_sets) };
    if result != vk::Result::SUCCESS || descriptor_sets.is_null() || count == 0 {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let sets = unsafe { std::slice::from_raw_parts(descriptor_sets, count as usize) };
    let ids: Vec<godray_core::ObjectId> = sets
        .iter()
        .map(|set| state::object_id_of(ObjectKind::DescriptorSet, handle_of(*set)))
        .collect();
    state::forget_descriptor_sets_shared(&ids);
    result
}

pub unsafe extern "system" fn reset_descriptor_pool(
    device: vk::Device,
    pool: vk::DescriptorPool,
    flags: vk::DescriptorPoolResetFlags,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.reset_descriptor_pool)(device, pool, flags) };
    if result != vk::Result::SUCCESS {
        return result;
    }
    if state::tables().capturing() {
        state::forget_descriptor_pool_shared(handle_of(pool));
    }
    result
}

pub unsafe extern "system" fn destroy_descriptor_pool(
    device: vk::Device,
    pool: vk::DescriptorPool,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_descriptor_pool)(device, pool, allocator) };
    if state::tables().capturing() {
        state::forget_descriptor_pool_shared(handle_of(pool));
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawImageInfo {
    sampler: u64,
    image_view: u64,
    image_layout: u32,
    _padding: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawBufferInfo {
    buffer: u64,
    offset: u64,
    range: u64,
}

pub(crate) fn template_bindings(
    template: &state::UpdateTemplateData,
    data: *const std::ffi::c_void,
) -> Vec<DescriptorBindingContent> {
    if data.is_null() {
        state::warning_now("a descriptor update template was applied with null data".to_owned());
        return Vec::new();
    }
    let base = data.cast::<u8>();
    let mut bindings = Vec::new();
    for entry in &template.entries {
        let element_size = match entry.descriptor_type {
            4 | 5 | 1_000_570_000 | 1_000_460_000 => 8,
            _ => 24,
        };
        let stride = if entry.stride == 0 {
            element_size
        } else {
            entry.stride
        };
        for index in 0..entry.count {
            let pointer = unsafe { base.add((entry.offset + stride * u64::from(index)) as usize) };
            let array_index = entry.array_element + index;
            let Some(kind) = DescriptorKind::from_vulkan(entry.descriptor_type) else {
                state::warning_now(format!(
                    "descriptor update template descriptor type {} is not captured",
                    entry.descriptor_type
                ));
                continue;
            };
            match entry.descriptor_type {
                0..=3 | 10 => {
                    let info = unsafe { std::ptr::read_unaligned(pointer.cast::<RawImageInfo>()) };
                    let view = if info.image_view == 0 || entry.descriptor_type == 0 {
                        godray_core::ObjectId::NONE
                    } else {
                        state::object_id_of(ObjectKind::ImageView, info.image_view as usize)
                    };
                    let sampler = if info.sampler == 0 || !matches!(entry.descriptor_type, 0 | 1) {
                        None
                    } else {
                        Some(state::object_id_of(
                            ObjectKind::Sampler,
                            info.sampler as usize,
                        ))
                    };
                    bindings.push(DescriptorBindingContent {
                        binding: entry.binding,
                        array_index,
                        descriptor_type: kind,
                        content: DescriptorContent::Image {
                            view,
                            sampler,
                            layout: info.image_layout,
                        },
                    });
                }
                6..=9 => {
                    let info = unsafe { std::ptr::read_unaligned(pointer.cast::<RawBufferInfo>()) };
                    let buffer = state::object_id_of(ObjectKind::Buffer, info.buffer as usize);
                    bindings.push(DescriptorBindingContent {
                        binding: entry.binding,
                        array_index,
                        descriptor_type: kind,
                        content: DescriptorContent::Buffer {
                            buffer,
                            offset: info.offset,
                            size: info.range,
                        },
                    });
                }
                4 | 5 => {
                    let view = unsafe { std::ptr::read_unaligned(pointer.cast::<u64>()) };
                    bindings.push(DescriptorBindingContent {
                        binding: entry.binding,
                        array_index,
                        descriptor_type: kind,
                        content: DescriptorContent::TexelBuffer {
                            view: state::object_id_of(ObjectKind::BufferView, view as usize),
                        },
                    });
                }
                1_000_460_000 => {
                    let view = unsafe { std::ptr::read_unaligned(pointer.cast::<u64>()) };
                    bindings.push(DescriptorBindingContent {
                        binding: entry.binding,
                        array_index,
                        descriptor_type: kind,
                        content: DescriptorContent::Tensor {
                            view: state::object_id_of(ObjectKind::TensorView, view as usize),
                        },
                    });
                }
                1_000_570_000 => {
                    let address = unsafe { std::ptr::read_unaligned(pointer.cast::<u64>()) };
                    let (buffer, offset) = if address == 0 {
                        (godray_core::ObjectId::NONE, 0)
                    } else if let Some((buffer, offset)) = state::buffer_at_address(address) {
                        (buffer, offset)
                    } else {
                        state::blocker_now(format!(
                            "a partitioned acceleration structure descriptor update names device address {address:#x}, which belongs to no captured buffer, so replay cannot relocate it"
                        ));
                        (godray_core::ObjectId::NONE, 0)
                    };
                    bindings.push(DescriptorBindingContent {
                        binding: entry.binding,
                        array_index,
                        descriptor_type: kind,
                        content: DescriptorContent::DeviceAddress { buffer, offset },
                    });
                }
                descriptor_type => state::warning_now(format!(
                    "descriptor update template descriptor type {descriptor_type} is not captured"
                )),
            }
        }
    }
    bindings
}

pub unsafe extern "system" fn create_descriptor_update_template(
    device: vk::Device,
    create_info: *const vk::DescriptorUpdateTemplateCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    template: *mut vk::DescriptorUpdateTemplate,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = next.create_descriptor_update_template else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, template) };
    if result != vk::Result::SUCCESS || create_info.is_null() || template.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    let entries = if info.p_descriptor_update_entries.is_null() {
        Vec::new()
    } else {
        unsafe {
            std::slice::from_raw_parts(
                info.p_descriptor_update_entries,
                info.descriptor_update_entry_count as usize,
            )
        }
        .iter()
        .map(|entry| state::UpdateTemplateEntry {
            binding: entry.dst_binding,
            array_element: entry.dst_array_element,
            descriptor_type: entry.descriptor_type.as_raw() as u32,
            offset: entry.offset as u64,
            stride: entry.stride as u64,
            count: entry.descriptor_count,
        })
        .collect()
    };
    state::tables().update_templates_write().insert(
        handle_of(unsafe { *template }),
        state::UpdateTemplateData {
            bind_point: info.pipeline_bind_point.as_raw() as u32,
            entries,
        },
    );
    result
}

pub unsafe extern "system" fn destroy_descriptor_update_template(
    device: vk::Device,
    template: vk::DescriptorUpdateTemplate,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_descriptor_update_template,
        "vkDestroyDescriptorUpdateTemplate",
    ) else {
        return;
    };
    unsafe { destroy(device, template, allocator) };
    if state::tables().capturing() {
        state::tables()
            .update_templates_write()
            .remove(&handle_of(template));
    }
}

pub unsafe extern "system" fn update_descriptor_set_with_template(
    device: vk::Device,
    set: vk::DescriptorSet,
    template: vk::DescriptorUpdateTemplate,
    data: *const std::ffi::c_void,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(update) = state::next_function(
        next.update_descriptor_set_with_template,
        "vkUpdateDescriptorSetWithTemplate",
    ) else {
        return;
    };
    unsafe { update(device, set, template, data) };
    if !state::tables().capturing() || set.is_null() {
        return;
    }
    let Some(template_data) = state::update_template_of(handle_of(template)) else {
        state::warning_now(format!(
            "descriptor update template 0x{:x} was never captured",
            template.as_raw()
        ));
        return;
    };
    let set = state::object_id_of(ObjectKind::DescriptorSet, handle_of(set));
    let bindings = template_bindings(&template_data, data);
    if !bindings.is_empty() {
        state::apply_descriptor_write_shared(set, &bindings);
    }
}

pub unsafe extern "system" fn update_descriptor_sets(
    device: vk::Device,
    write_count: u32,
    writes: *const vk::WriteDescriptorSet<'_>,
    copy_count: u32,
    copies: *const vk::CopyDescriptorSet<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.update_descriptor_sets)(device, write_count, writes, copy_count, copies) };
    if !state::tables().capturing() {
        return;
    }
    let mut updates: std::collections::BTreeMap<
        godray_core::ObjectId,
        Vec<DescriptorBindingContent>,
    > = std::collections::BTreeMap::new();
    if !writes.is_null() {
        let writes = unsafe { std::slice::from_raw_parts(writes, write_count as usize) };
        for write in writes {
            if write.dst_set.is_null() {
                continue;
            }
            let set = state::object_id_of(ObjectKind::DescriptorSet, handle_of(write.dst_set));
            let bindings = descriptor_writes(write);
            updates.entry(set).or_default().extend(bindings);
        }
    }
    if !copies.is_null() {
        let copies = unsafe { std::slice::from_raw_parts(copies, copy_count as usize) };
        for copy in copies {
            if copy.src_set.is_null() || copy.dst_set.is_null() {
                continue;
            }
            let source = state::object_id_of(ObjectKind::DescriptorSet, handle_of(copy.src_set));
            let destination =
                state::object_id_of(ObjectKind::DescriptorSet, handle_of(copy.dst_set));
            let Some(bindings) = state::descriptor_bindings_shared(source) else {
                continue;
            };
            let copied: Vec<DescriptorBindingContent> = bindings
                .iter()
                .filter(|binding| {
                    binding.binding == copy.src_binding
                        && binding.array_index >= copy.src_array_element
                        && binding.array_index
                            < copy.src_array_element.saturating_add(copy.descriptor_count)
                })
                .map(|binding| DescriptorBindingContent {
                    binding: copy.dst_binding,
                    array_index: copy.dst_array_element
                        + (binding.array_index - copy.src_array_element),
                    descriptor_type: binding.descriptor_type,
                    content: binding.content.clone(),
                })
                .collect();
            updates.entry(destination).or_default().extend(copied);
        }
    }
    for (set, bindings) in updates {
        if bindings.is_empty() {
            continue;
        }
        state::apply_descriptor_write_shared(set, &bindings);
    }
}

pub(crate) fn descriptor_writes(
    write: &vk::WriteDescriptorSet<'_>,
) -> Vec<DescriptorBindingContent> {
    let contents = descriptor_contents(write);
    if contents.is_empty() {
        return Vec::new();
    }
    let set = state::object_id_of(ObjectKind::DescriptorSet, handle_of(write.dst_set));
    let Some(targets) = state::descriptor_write_targets(
        set,
        write.dst_binding,
        write.dst_array_element,
        contents.len(),
    ) else {
        state::warning_now(format!(
            "descriptor write targets set #{set}, which the capture does not hold"
        ));
        return Vec::new();
    };
    if targets.len() != contents.len() {
        state::warning_now(format!(
            "descriptor write to set #{set} binding {} updates {} descriptors, but the set holds only {} array elements from that element on",
            write.dst_binding,
            contents.len(),
            targets.len()
        ));
        return Vec::new();
    }
    assemble(targets, contents)
}

pub(crate) fn push_descriptor_writes(
    layout: ObjectId,
    set: u32,
    write: &vk::WriteDescriptorSet<'_>,
) -> Vec<DescriptorBindingContent> {
    let contents = descriptor_contents(write);
    if contents.is_empty() {
        return Vec::new();
    }
    let Some(targets) = state::push_descriptor_targets(
        layout,
        set,
        write.dst_binding,
        write.dst_array_element,
        contents.len(),
    ) else {
        state::warning_now(format!(
            "push descriptor write targets set {set} of layout #{layout}, which the capture does not hold"
        ));
        return Vec::new();
    };
    if targets.len() != contents.len() {
        state::warning_now(format!(
            "push descriptor write to set {set} binding {} updates {} descriptors, but the set layout holds only {} array elements from that element on",
            write.dst_binding,
            contents.len(),
            targets.len()
        ));
        return Vec::new();
    }
    assemble(targets, contents)
}

fn assemble(
    targets: Vec<(u32, u32)>,
    contents: Vec<(DescriptorKind, DescriptorContent)>,
) -> Vec<DescriptorBindingContent> {
    targets
        .into_iter()
        .zip(contents)
        .map(
            |((binding, array_index), (descriptor_type, content))| DescriptorBindingContent {
                binding,
                array_index,
                descriptor_type,
                content,
            },
        )
        .collect()
}

fn descriptor_contents(
    write: &vk::WriteDescriptorSet<'_>,
) -> Vec<(DescriptorKind, DescriptorContent)> {
    let descriptor_type = write.descriptor_type.as_raw() as u32;
    let Some(kind) = DescriptorKind::from_vulkan(descriptor_type) else {
        state::warning_now(format!("descriptor type {descriptor_type} is not captured"));
        return Vec::new();
    };
    if descriptor_type == 1_000_570_000 {
        let Some(pointer) = (unsafe {
            crate::layer::ffi::chain_find::<crate::layer::address::WriteDescriptorSetPartitionedAccelerationStructureNv>(
                write.p_next,
                crate::layer::address::STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET_PARTITIONED_ACCELERATION_STRUCTURE_NV,
            )
        }) else {
            state::blocker_now(
                "a partitioned acceleration structure descriptor write carried no VkWriteDescriptorSetPartitionedAccelerationStructureNV, so its target address cannot be replayed"
                    .to_owned(),
            );
            return Vec::new();
        };
        let info = unsafe { &*pointer };
        if info.p_acceleration_structures.is_null() {
            return Vec::new();
        }
        let addresses = unsafe {
            std::slice::from_raw_parts(
                info.p_acceleration_structures,
                info.acceleration_structure_count as usize,
            )
        };
        return addresses
            .iter()
            .map(|&address| {
                let (buffer, offset) = if address == 0 {
                    (godray_core::ObjectId::NONE, 0)
                } else if let Some((buffer, offset)) = state::buffer_at_address(address) {
                    (buffer, offset)
                } else {
                    state::blocker_now(format!(
                        "a partitioned acceleration structure descriptor names device address {address:#x}, which belongs to no captured buffer, so replay cannot relocate it"
                    ));
                    (godray_core::ObjectId::NONE, 0)
                };
                (
                    kind,
                    DescriptorContent::DeviceAddress { buffer, offset },
                )
            })
            .collect();
    }
    let tensor_type = godray_model::vulkan::tensor::DESCRIPTOR_TYPE_TENSOR_ARM as u32;
    if descriptor_type == tensor_type {
        let Some(pointer) = (unsafe {
            crate::layer::ffi::chain_find::<godray_model::vulkan::tensor::WriteDescriptorSetTensorArm>(
                write.p_next,
                godray_model::vulkan::tensor::STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET_TENSOR_ARM,
            )
        }) else {
            state::blocker_now(
                "a tensor descriptor write carried no VkWriteDescriptorSetTensorARM, so replay cannot reconstruct its views"
                    .to_owned(),
            );
            return Vec::new();
        };
        let info = unsafe { &*pointer };
        if info.p_tensor_views.is_null() || info.tensor_view_count == 0 {
            return Vec::new();
        }
        let views = unsafe {
            std::slice::from_raw_parts(info.p_tensor_views, info.tensor_view_count as usize)
        };
        return views
            .iter()
            .map(|view| {
                (
                    kind,
                    DescriptorContent::Tensor {
                        view: state::object_id_of(ObjectKind::TensorView, *view as usize),
                    },
                )
            })
            .collect();
    }
    match write.descriptor_type {
        vk::DescriptorType::SAMPLER
        | vk::DescriptorType::COMBINED_IMAGE_SAMPLER
        | vk::DescriptorType::SAMPLED_IMAGE
        | vk::DescriptorType::STORAGE_IMAGE
        | vk::DescriptorType::INPUT_ATTACHMENT => {
            if write.p_image_info.is_null() {
                return Vec::new();
            }
            let images = unsafe {
                std::slice::from_raw_parts(write.p_image_info, write.descriptor_count as usize)
            };
            let takes_view = !matches!(write.descriptor_type, vk::DescriptorType::SAMPLER);
            let takes_sampler = matches!(
                write.descriptor_type,
                vk::DescriptorType::SAMPLER | vk::DescriptorType::COMBINED_IMAGE_SAMPLER
            );
            images
                .iter()
                .map(|image| {
                    let view = if takes_view {
                        state::object_id_of(ObjectKind::ImageView, handle_of(image.image_view))
                    } else {
                        godray_core::ObjectId::NONE
                    };
                    let sampler = if takes_sampler && !image.sampler.is_null() {
                        Some(state::object_id_of(
                            ObjectKind::Sampler,
                            handle_of(image.sampler),
                        ))
                    } else {
                        None
                    };
                    (
                        kind,
                        DescriptorContent::Image {
                            view,
                            sampler,
                            layout: image.image_layout.as_raw() as u32,
                        },
                    )
                })
                .collect()
        }
        vk::DescriptorType::UNIFORM_BUFFER
        | vk::DescriptorType::STORAGE_BUFFER
        | vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC
        | vk::DescriptorType::STORAGE_BUFFER_DYNAMIC => {
            if write.p_buffer_info.is_null() {
                return Vec::new();
            }
            let buffers = unsafe {
                std::slice::from_raw_parts(write.p_buffer_info, write.descriptor_count as usize)
            };
            buffers
                .iter()
                .map(|buffer| {
                    let buffer_id =
                        state::object_id_of(ObjectKind::Buffer, handle_of(buffer.buffer));
                    (
                        kind,
                        DescriptorContent::Buffer {
                            buffer: buffer_id,
                            offset: buffer.offset,
                            size: buffer.range,
                        },
                    )
                })
                .collect()
        }
        vk::DescriptorType::UNIFORM_TEXEL_BUFFER | vk::DescriptorType::STORAGE_TEXEL_BUFFER => {
            if write.p_texel_buffer_view.is_null() {
                return Vec::new();
            }
            let views = unsafe {
                std::slice::from_raw_parts(
                    write.p_texel_buffer_view,
                    write.descriptor_count as usize,
                )
            };
            views
                .iter()
                .map(|view| {
                    (
                        kind,
                        DescriptorContent::TexelBuffer {
                            view: state::object_id_of(ObjectKind::BufferView, handle_of(*view)),
                        },
                    )
                })
                .collect()
        }
        vk::DescriptorType::ACCELERATION_STRUCTURE_KHR => {
            let Some(pointer) = (unsafe {
                crate::layer::ffi::chain_find::<vk::WriteDescriptorSetAccelerationStructureKHR<'_>>(
                    write.p_next,
                    vk::StructureType::WRITE_DESCRIPTOR_SET_ACCELERATION_STRUCTURE_KHR.as_raw(),
                )
            }) else {
                return Vec::new();
            };
            let info = unsafe { &*pointer };
            if info.p_acceleration_structures.is_null() {
                return Vec::new();
            }
            let structures = unsafe {
                std::slice::from_raw_parts(
                    info.p_acceleration_structures,
                    info.acceleration_structure_count as usize,
                )
            };
            structures
                .iter()
                .map(|structure| {
                    (
                        kind,
                        DescriptorContent::AccelerationStructure {
                            acceleration_structure: state::object_id_of(
                                ObjectKind::AccelerationStructure,
                                handle_of(*structure),
                            ),
                        },
                    )
                })
                .collect()
        }
        vk::DescriptorType::ACCELERATION_STRUCTURE_NV => {
            let Some(pointer) = (unsafe {
                crate::layer::ffi::chain_find::<vk::WriteDescriptorSetAccelerationStructureNV<'_>>(
                    write.p_next,
                    vk::StructureType::WRITE_DESCRIPTOR_SET_ACCELERATION_STRUCTURE_NV.as_raw(),
                )
            }) else {
                return Vec::new();
            };
            let info = unsafe { &*pointer };
            if info.p_acceleration_structures.is_null() {
                return Vec::new();
            }
            let structures = unsafe {
                std::slice::from_raw_parts(
                    info.p_acceleration_structures,
                    info.acceleration_structure_count as usize,
                )
            };
            structures
                .iter()
                .map(|structure| {
                    (
                        kind,
                        DescriptorContent::AccelerationStructure {
                            acceleration_structure: state::object_id_of(
                                ObjectKind::AccelerationStructure,
                                handle_of(*structure),
                            ),
                        },
                    )
                })
                .collect()
        }
        vk::DescriptorType::INLINE_UNIFORM_BLOCK => {
            let Some(pointer) = (unsafe {
                crate::layer::ffi::chain_find::<vk::WriteDescriptorSetInlineUniformBlock<'_>>(
                    write.p_next,
                    vk::StructureType::WRITE_DESCRIPTOR_SET_INLINE_UNIFORM_BLOCK.as_raw(),
                )
            }) else {
                return Vec::new();
            };
            let info = unsafe { &*pointer };
            let bytes = if info.p_data.is_null() || info.data_size == 0 {
                Vec::new()
            } else {
                unsafe {
                    std::slice::from_raw_parts(info.p_data.cast::<u8>(), info.data_size as usize)
                }
                .to_vec()
            };
            vec![(kind, DescriptorContent::InlineUniform { bytes })]
        }
        _ => {
            state::warning_now(format!("descriptor type {descriptor_type} is not captured"));
            Vec::new()
        }
    }
}

pub unsafe extern "system" fn create_swapchain(
    device: vk::Device,
    create_info: *const vk::SwapchainCreateInfoKHR<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    swapchain: *mut vk::SwapchainKHR,
) -> vk::Result {
    let (next_create, capturing, physical) = {
        let Some(next) = state::device_next(device) else {
            return vk::Result::ERROR_INITIALIZATION_FAILED;
        };
        let Some(next_create) = next.create_swapchain else {
            return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
        };
        (
            next_create,
            state::tables().capturing(),
            state::physical_device_of_shared(device),
        )
    };
    let mut usage = if capturing && !create_info.is_null() {
        physical
            .map(|physical| safe_swapchain_usage(physical, unsafe { &*create_info }))
            .unwrap_or_else(|| unsafe { *create_info }.image_usage)
    } else {
        vk::ImageUsageFlags::empty()
    };
    let mut patched = match create_info.is_null() {
        true => None,
        false => Some(unsafe { *create_info }),
    };
    if let Some(info) = patched.as_mut() {
        info.image_usage = usage;
    }
    let patched_differs = capturing
        && patched
            .is_some_and(|patched| patched.image_usage != unsafe { *create_info }.image_usage);
    let info = match (&patched, patched_differs) {
        (Some(patched), true) => patched as *const vk::SwapchainCreateInfoKHR<'_>,
        _ => create_info,
    };
    let mut result = unsafe { next_create(device, info, allocator, swapchain) };
    if patched_differs && result != vk::Result::SUCCESS {
        result = unsafe { next_create(device, create_info, allocator, swapchain) };
        usage = unsafe { *create_info }.image_usage;
    }
    if result != vk::Result::SUCCESS && result != vk::Result::SUBOPTIMAL_KHR {
        return result;
    }
    if swapchain.is_null() || create_info.is_null() {
        return result;
    }
    state::mark_presenting_device(device);
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    let readable = usage.contains(vk::ImageUsageFlags::TRANSFER_SRC);
    let object = translate::swapchain(info);
    state::register_swapchain_shared(
        unsafe { *swapchain },
        crate::layer::state::SwapchainTemplate {
            format: info.image_format.as_raw() as u32,
            extent: [info.image_extent.width, info.image_extent.height],
            usage: usage.as_raw(),
            readable,
            array_layers: info.image_array_layers.max(1),
            flags: info.flags.as_raw(),
            compression: object.compression.clone(),
        },
    );
    state::register_object_shared(
        device,
        ObjectKind::Swapchain,
        handle_of(unsafe { *swapchain }),
        Object::Swapchain(object),
        ResourceEntry::Other,
    );
    result
}

fn safe_swapchain_usage(
    physical: vk::PhysicalDevice,
    info: &vk::SwapchainCreateInfoKHR<'_>,
) -> vk::ImageUsageFlags {
    let supported = state::surface_supported_usage_shared(physical, info.surface);
    let wanted = info.image_usage | vk::ImageUsageFlags::TRANSFER_SRC;
    match supported {
        Some(supported) if supported.contains(vk::ImageUsageFlags::TRANSFER_SRC) => wanted,
        Some(_) => info.image_usage,
        None => info.image_usage,
    }
}

pub unsafe extern "system" fn destroy_swapchain(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(next_destroy) = state::next_function(next.destroy_swapchain, "vkDestroySwapchainKHR")
    else {
        return;
    };
    let images = { state::unregister_swapchain_shared(swapchain) };
    state::settle_resources(images.iter().copied());
    unsafe { next_destroy(device, swapchain, allocator) };
    for image in images {
        state::destroy_resource_shared(ObjectKind::Image, image);
    }
    state::destroy_object_shared(ObjectKind::Swapchain, handle_of(swapchain));
}

pub unsafe extern "system" fn get_device_queue(
    device: vk::Device,
    queue_family_index: u32,
    queue_index: u32,
    queue: *mut vk::Queue,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.get_device_queue)(device, queue_family_index, queue_index, queue) };
    if queue.is_null() {
        return;
    }
    let handle = unsafe { *queue };
    state::register_queue_shared(
        handle,
        queue_family_index,
        queue_index,
        next,
        device.as_raw() as usize,
    );
}

pub unsafe extern "system" fn get_device_queue2(
    device: vk::Device,
    info: *const vk::DeviceQueueInfo2,
    queue: *mut vk::Queue,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(next_get) = state::next_function(next.get_device_queue2, "vkGetDeviceQueue2") else {
        return;
    };
    unsafe { next_get(device, info, queue) };
    if queue.is_null() || info.is_null() {
        return;
    }
    let handle = unsafe { *queue };
    let info = unsafe { &*info };
    state::register_queue_shared(
        handle,
        info.queue_family_index,
        info.queue_index,
        next,
        device.as_raw() as usize,
    );
}

fn kind_for_object_type(object_type: vk::ObjectType) -> Option<ObjectKind> {
    Some(match object_type {
        vk::ObjectType::BUFFER => ObjectKind::Buffer,
        vk::ObjectType::IMAGE => ObjectKind::Image,
        vk::ObjectType::IMAGE_VIEW => ObjectKind::ImageView,
        vk::ObjectType::SAMPLER => ObjectKind::Sampler,
        vk::ObjectType::SHADER_EXT => ObjectKind::Shader,
        vk::ObjectType::RENDER_PASS => ObjectKind::RenderPass,
        vk::ObjectType::FRAMEBUFFER => ObjectKind::Framebuffer,
        vk::ObjectType::DESCRIPTOR_SET_LAYOUT => ObjectKind::DescriptorSetLayout,
        vk::ObjectType::PIPELINE_LAYOUT => ObjectKind::PipelineLayout,
        vk::ObjectType::DESCRIPTOR_SET => ObjectKind::DescriptorSet,
        vk::ObjectType::SWAPCHAIN_KHR => ObjectKind::Swapchain,
        vk::ObjectType::COMMAND_BUFFER => ObjectKind::CommandBuffer,
        vk::ObjectType::DEVICE_MEMORY => ObjectKind::Memory,
        vk::ObjectType::SEMAPHORE => ObjectKind::Semaphore,
        _ => return None,
    })
}

fn name_object(object_type: vk::ObjectType, handle: u64, name: String) {
    if object_type == vk::ObjectType::PIPELINE {
        let handle = handle as usize;
        state::name_object_shared(ObjectKind::GraphicsPipeline, handle, name.clone());
        state::name_object_shared(ObjectKind::ComputePipeline, handle, name);
        return;
    }
    if let Some(kind) = kind_for_object_type(object_type) {
        state::name_object_shared(kind, handle as usize, name);
    }
}

pub unsafe extern "system" fn set_debug_utils_object_name(
    device: vk::Device,
    name_info: *const vk::DebugUtilsObjectNameInfoEXT<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(next_set) = next.set_debug_utils_object_name else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { next_set(device, name_info) };
    if result != vk::Result::SUCCESS || name_info.is_null() {
        return result;
    }
    let info = unsafe { &*name_info };
    if info.p_object_name.is_null() {
        return result;
    }
    let name = translate::c_string(info.p_object_name);
    if !state::tables().capturing() {
        return result;
    }
    name_object(info.object_type, info.object_handle, name);
    result
}

pub unsafe extern "system" fn debug_marker_set_object_name(
    device: vk::Device,
    name_info: *const vk::DebugMarkerObjectNameInfoEXT<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(next_set) = next.debug_marker_set_object_name else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { next_set(device, name_info) };
    if result != vk::Result::SUCCESS || name_info.is_null() {
        return result;
    }
    let info = unsafe { &*name_info };
    if info.p_object_name.is_null() {
        return result;
    }
    let object_type = match info.object_type {
        vk::DebugReportObjectTypeEXT::BUFFER => vk::ObjectType::BUFFER,
        vk::DebugReportObjectTypeEXT::IMAGE => vk::ObjectType::IMAGE,
        vk::DebugReportObjectTypeEXT::IMAGE_VIEW => vk::ObjectType::IMAGE_VIEW,
        vk::DebugReportObjectTypeEXT::SAMPLER => vk::ObjectType::SAMPLER,
        vk::DebugReportObjectTypeEXT::SHADER_MODULE => vk::ObjectType::SHADER_EXT,
        vk::DebugReportObjectTypeEXT::RENDER_PASS => vk::ObjectType::RENDER_PASS,
        vk::DebugReportObjectTypeEXT::FRAMEBUFFER => vk::ObjectType::FRAMEBUFFER,
        vk::DebugReportObjectTypeEXT::DESCRIPTOR_SET_LAYOUT => {
            vk::ObjectType::DESCRIPTOR_SET_LAYOUT
        }
        vk::DebugReportObjectTypeEXT::PIPELINE_LAYOUT => vk::ObjectType::PIPELINE_LAYOUT,
        vk::DebugReportObjectTypeEXT::PIPELINE => vk::ObjectType::PIPELINE,
        vk::DebugReportObjectTypeEXT::DESCRIPTOR_SET => vk::ObjectType::DESCRIPTOR_SET,
        vk::DebugReportObjectTypeEXT::COMMAND_BUFFER => vk::ObjectType::COMMAND_BUFFER,
        vk::DebugReportObjectTypeEXT::SWAPCHAIN_KHR => vk::ObjectType::SWAPCHAIN_KHR,
        vk::DebugReportObjectTypeEXT::DEVICE_MEMORY => vk::ObjectType::DEVICE_MEMORY,
        vk::DebugReportObjectTypeEXT::SEMAPHORE => vk::ObjectType::SEMAPHORE,
        _ => return result,
    };
    let name = translate::c_string(info.p_object_name);
    if !state::tables().capturing() {
        return result;
    }
    name_object(object_type, info.object, name);
    result
}

pub unsafe extern "system" fn get_swapchain_images(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    count: *mut u32,
    images: *mut vk::Image,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(next_get) = next.get_swapchain_images else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { next_get(device, swapchain, count, images) };
    if result != vk::Result::SUCCESS || images.is_null() || count.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let Some(template) = state::swapchain_template_shared(swapchain) else {
        state::warning_now("swapchain images queried for an unknown swapchain".to_owned());
        return result;
    };
    let format = vk::Format::from_raw(template.format as i32);
    let created = unsafe { std::slice::from_raw_parts(images, *count as usize) };
    for image in created {
        let handle = handle_of(*image);
        let object = Object::Image(godray_model::vulkan::Image {
            extent: [template.extent[0], template.extent[1], 1],
            format: template.format,
            external_format: None,
            external_properties: None,
            migration_format: None,
            migration_sampled: false,
            mip_levels: 1,
            array_layers: template.array_layers,
            samples: 1,
            usage: u64::from(template.usage),
            usage_flags2: false,
            flags: u64::from(godray_model::vulkan::swapchain_image_flags(template.flags)),
            create_flags2: false,
            tiling: vk::ImageTiling::OPTIMAL.as_raw() as u32,
            drm_format_modifier: None,
            image_type: vk::ImageType::TYPE_2D.as_raw() as u32,
            sharing_mode: vk::SharingMode::EXCLUSIVE.as_raw() as u32,
            queue_families: Vec::new(),
            view_formats: Vec::new(),
            stencil_usage: None,
            stencil_usage_flags2: false,
            external_handle_types: 0,
            downsample_factors: None,
            optical_flow_usage: None,
            tiling_control: None,
            compression: template.compression.clone(),
            initial_layout: vk::ImageLayout::UNDEFINED.as_raw() as u32,
            memory: godray_model::vulkan::MemoryBinding::default(),
            memory_group: None,
            video_profiles: Vec::new(),
        });
        let pixel_format = translate::pixel_format(format);
        let aspects = pixel_format.map_or(godray_model::vulkan::layout::ALL_ASPECTS, |format| {
            godray_model::vulkan::layout::aspect_mask(format)
        });
        let joint = state::device_features_shared(device)
            .is_some_and(|features| !features.separate_depth_stencil_layouts)
            && pixel_format.is_some_and(godray_image::PixelFormat::combines_depth_stencil);
        let entry = ResourceEntry::Image {
            device: device.as_raw() as usize,
            format: template.format,
            pixel_format,
            extent: [template.extent[0], template.extent[1], 1],
            mip_levels: 1,
            array_layers: template.array_layers,
            samples: 1,
            usage: 0,
            linear: false,
            sparse: false,
            layouts: tracked_layouts(
                1,
                template.array_layers,
                aspects,
                vk::ImageLayout::UNDEFINED.as_raw() as u32,
                joint,
            ),
            swapchain: true,
            readable: template.readable,
            sampled: true,
            mutable: false,
            owner: crate::layer::state::Ownership::Unused,
            android: None,
            sampled_migration: None,
        };
        if state::object_known_shared(ObjectKind::Image, handle) {
            let id = state::object_id_of(ObjectKind::Image, handle);
            if state::swapchain_has_image_shared(swapchain, id) {
                continue;
            }
            state::update_object_shared(id, |existing| *existing = object);
            state::replace_resource_entry_shared(id, entry);
            state::register_swapchain_image_shared(swapchain, id);
            continue;
        }
        let id = state::register_object_shared(device, ObjectKind::Image, handle, object, entry);
        state::register_swapchain_image_shared(swapchain, id);
    }
    let swapchain_id = state::object_id_of(ObjectKind::Swapchain, handle_of(swapchain));
    let image_count = unsafe { *count };
    state::update_object_shared(swapchain_id, |object| {
        if let Object::Swapchain(swapchain_object) = object {
            swapchain_object.image_count = image_count;
        }
    });
    result
}

pub unsafe extern "system" fn acquire_next_image(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    timeout: u64,
    semaphore: vk::Semaphore,
    fence: vk::Fence,
    image_index: *mut u32,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(next_acquire) = next.acquire_next_image else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { next_acquire(device, swapchain, timeout, semaphore, fence, image_index) };
    if result == vk::Result::ERROR_DEVICE_LOST {
        crate::layer::fault::device_lost("vkAcquireNextImageKHR", result);
    }
    if result != vk::Result::SUCCESS && result != vk::Result::SUBOPTIMAL_KHR {
        return result;
    }
    if image_index.is_null() {
        return result;
    }
    let index = unsafe { *image_index };
    if !state::tables().capturing() {
        return result;
    }
    let semaphore = if semaphore.as_raw() == 0 {
        None
    } else {
        Some(state::object_id_of(
            ObjectKind::Semaphore,
            handle_of(semaphore),
        ))
    };
    let _stage = crate::layer::order::stage_gate();
    let _order = crate::layer::order::submission_order();
    let mut layer = state::layer();
    layer.record_acquire(swapchain, index, semaphore, 1, None);
    result
}

pub unsafe extern "system" fn acquire_next_image2(
    device: vk::Device,
    acquire_info: *const vk::AcquireNextImageInfoKHR<'_>,
    image_index: *mut u32,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(next_acquire) = next.acquire_next_image2 else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { next_acquire(device, acquire_info, image_index) };
    if result == vk::Result::ERROR_DEVICE_LOST {
        crate::layer::fault::device_lost("vkAcquireNextImage2KHR", result);
    }
    if result != vk::Result::SUCCESS && result != vk::Result::SUBOPTIMAL_KHR {
        return result;
    }
    if image_index.is_null() || acquire_info.is_null() {
        return result;
    }
    let info = unsafe { &*acquire_info };
    let index = unsafe { *image_index };
    if !state::tables().capturing() {
        return result;
    }
    let semaphore = if info.semaphore.as_raw() == 0 {
        None
    } else {
        Some(state::object_id_of(
            ObjectKind::Semaphore,
            handle_of(info.semaphore),
        ))
    };
    let _stage = crate::layer::order::stage_gate();
    let _order = crate::layer::order::submission_order();
    let mut layer = state::layer();
    layer.record_acquire(info.swapchain, index, semaphore, info.device_mask, None);
    result
}

pub unsafe extern "system" fn allocate_memory(
    device: vk::Device,
    allocate_info: *const vk::MemoryAllocateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    memory: *mut vk::DeviceMemory,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.allocate_memory)(device, allocate_info, allocator, memory) };
    if result != vk::Result::SUCCESS || memory.is_null() || allocate_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*allocate_info };
    let external = match external_memory_info(info.p_next) {
        Ok(external) => external,
        Err(message) => {
            state::blocker_now(message);
            None
        }
    };
    let external_present = external.is_some();
    let host_pointer_import = external
        .as_ref()
        .and_then(|external| external.import)
        .filter(|handle| handle.kind == godray_model::vulkan::ExternalHandleKind::HostPointer);
    let android_pointer = external
        .as_ref()
        .and_then(|external| external.import)
        .filter(|handle| {
            handle.kind == godray_model::vulkan::ExternalHandleKind::AndroidHardwareBuffer
        })
        .map(|handle| handle.value as usize);
    if let Some(pointer) = android_pointer {
        unsafe {
            crate::layer::android::probe(device, pointer as *mut std::ffi::c_void);
        }
    }
    let created = unsafe { *memory };
    let (allocation_flags, device_mask) = translate::chain_memory_allocate_flags(info.p_next);
    let object = Object::Memory(Memory {
        allocation_size: info.allocation_size,
        memory_type_index: info.memory_type_index,
        dedicated: dedicated_target(info.p_next),
        external,
        device_address_alignment: crate::layer::translate::chain_device_address_alignment(
            info.p_next,
        ),
        allocation_flags,
        device_mask,
    });
    state::register_object_shared(
        device,
        ObjectKind::Memory,
        handle_of(created),
        object,
        ResourceEntry::Other,
    );
    let id = state::object_id_of(ObjectKind::Memory, handle_of(created));
    if let Some(pointer) = android_pointer {
        crate::layer::android::register_import(id, pointer);
    }
    tables()
        .memory_objects
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            id,
            crate::layer::state::MemoryObject {
                handle: created.as_raw() as usize,
                device: device.as_raw() as usize,
                size: info.allocation_size,
                memory_type_index: info.memory_type_index,
            },
        );
    if external_present && host_pointer_import.is_none() {
        crate::layer::writerproof::poison(id);
    }
    if let Some(handle) = host_pointer_import {
        let pointer = usize::try_from(handle.value).unwrap_or(0);
        if pointer != 0 && info.allocation_size != 0 {
            state::record_host_pointer_mapping(created, pointer, info.allocation_size);
            crate::layer::hostpointer::register(id, pointer, info.allocation_size);
        } else {
            state::warning_now(format!(
                "imported host pointer memory #{id} carries no readable host range, so its host writes are untracked"
            ));
        }
    }
    if let Some(external) = state::object_clone_of(id)
        .and_then(|object| match object {
            Object::Memory(memory) => memory.external,
            _ => None,
        })
        .filter(|external| external.import.is_some())
    {
        let import = external.import.expect("filtered import");
        if let Some(origin) = state::memory_external_origin(&import) {
            state::update_object_shared(id, |object| {
                if let Object::Memory(memory) = object
                    && let Some(external) = memory.external.as_mut()
                {
                    external.origin = Some(origin);
                }
            });
        }
    }
    result
}

fn external_memory_info(
    p_next: *const std::ffi::c_void,
) -> Result<Option<godray_model::vulkan::ExternalMemory>, String> {
    let export = unsafe {
        crate::layer::ffi::chain_find::<vk::ExportMemoryAllocateInfo<'_>>(
            p_next,
            vk::StructureType::EXPORT_MEMORY_ALLOCATE_INFO.as_raw(),
        )
        .map(|info| *info)
    };
    let export_nv = unsafe {
        crate::layer::ffi::chain_find::<vk::ExportMemoryAllocateInfoNV<'_>>(
            p_next,
            vk::StructureType::EXPORT_MEMORY_ALLOCATE_INFO_NV.as_raw(),
        )
        .map(|info| *info)
    };
    let export_handle_types = export
        .map(|info| info.handle_types.as_raw())
        .or_else(|| export_nv.map(|info| info.handle_types.as_raw()))
        .unwrap_or(0);
    let mut external = godray_model::vulkan::ExternalMemory {
        export_handle_types,
        ..Default::default()
    };
    if let Some(info) = unsafe {
        crate::layer::ffi::chain_find::<vk::ImportMemoryWin32HandleInfoKHR<'_>>(
            p_next,
            vk::StructureType::IMPORT_MEMORY_WIN32_HANDLE_INFO_KHR.as_raw(),
        )
        .map(|info| *info)
    } {
        if info.handle == 0 {
            return Err(
                "an imported external memory named a Win32 handle that was zero, so its content cannot be captured"
                    .to_owned(),
            );
        }
        external.import = Some(godray_model::vulkan::ExternalHandle {
            kind: godray_model::vulkan::ExternalHandleKind::Win32,
            handle_type: info.handle_type.as_raw(),
            value: info.handle as usize as u64,
        });
        return Ok(Some(external));
    }
    if let Some(info) = unsafe {
        crate::layer::ffi::chain_find::<vk::ImportMemoryWin32HandleInfoNV<'_>>(
            p_next,
            vk::StructureType::IMPORT_MEMORY_WIN32_HANDLE_INFO_NV.as_raw(),
        )
        .map(|info| *info)
    } {
        if info.handle == 0 {
            return Err(
                "an imported external memory named an NV Win32 handle that was zero, so its content cannot be captured"
                    .to_owned(),
            );
        }
        external.import = Some(godray_model::vulkan::ExternalHandle {
            kind: godray_model::vulkan::ExternalHandleKind::Win32,
            handle_type: info.handle_type.as_raw(),
            value: info.handle as usize as u64,
        });
        return Ok(Some(external));
    }
    if let Some(info) = unsafe {
        crate::layer::ffi::chain_find::<vk::ImportMemoryFdInfoKHR<'_>>(
            p_next,
            vk::StructureType::IMPORT_MEMORY_FD_INFO_KHR.as_raw(),
        )
        .map(|info| *info)
    } {
        if info.fd < 0 {
            return Err(
                "an imported external memory named a file descriptor below zero, so its content cannot be captured"
                    .to_owned(),
            );
        }
        external.import = Some(godray_model::vulkan::ExternalHandle {
            kind: godray_model::vulkan::ExternalHandleKind::Fd,
            handle_type: info.handle_type.as_raw(),
            value: info.fd as u64,
        });
        return Ok(Some(external));
    }
    if let Some(pointer) = unsafe {
        crate::layer::ffi::chain_find::<vk::ImportMemoryHostPointerInfoEXT<'_>>(
            p_next,
            vk::StructureType::IMPORT_MEMORY_HOST_POINTER_INFO_EXT.as_raw(),
        )
    } {
        let info = unsafe { &*pointer };
        if info.p_host_pointer.is_null() {
            return Err(
                "an imported external memory named a null host pointer, so its content cannot be captured"
                    .to_owned(),
            );
        }
        external.import = Some(godray_model::vulkan::ExternalHandle {
            kind: godray_model::vulkan::ExternalHandleKind::HostPointer,
            handle_type: info.handle_type.as_raw(),
            value: info.p_host_pointer as usize as u64,
        });
        return Ok(Some(external));
    }
    if let Some(pointer) = unsafe {
        crate::layer::ffi::chain_find::<vk::ImportAndroidHardwareBufferInfoANDROID<'_>>(
            p_next,
            vk::StructureType::IMPORT_ANDROID_HARDWARE_BUFFER_INFO_ANDROID.as_raw(),
        )
    } {
        let buffer = unsafe { (*pointer).buffer };
        if buffer.is_null() {
            return Err(
                "an imported external memory named a null Android hardware buffer, so its content cannot be captured"
                    .to_owned(),
            );
        }
        external.import = Some(godray_model::vulkan::ExternalHandle {
            kind: godray_model::vulkan::ExternalHandleKind::AndroidHardwareBuffer,
            handle_type: godray_model::vulkan::ANDROID_HARDWARE_BUFFER_HANDLE_TYPE,
            value: buffer as usize as u64,
        });
        return Ok(Some(external));
    }
    if unsafe {
        crate::layer::ffi::chain_find::<std::ffi::c_void>(
            p_next,
            vk::StructureType::IMPORT_MEMORY_ZIRCON_HANDLE_INFO_FUCHSIA.as_raw(),
        )
    }
    .is_some()
    {
        return Err(
            "the captured program imported device memory through VkImportMemoryZirconHandleInfoFUCHSIA, whose lifetime and content live outside the capture, so replay cannot reconstruct it"
                .to_owned(),
        );
    }
    if export_handle_types == 0 {
        Ok(None)
    } else {
        Ok(Some(external))
    }
}

fn note_exported_memory(memory: vk::DeviceMemory, handle: godray_model::vulkan::ExternalHandle) {
    if memory.is_null() || !state::tables().capturing() {
        return;
    }
    let id = state::object_id_or_none(ObjectKind::Memory, handle_of(memory));
    if !id.is_none() {
        state::note_memory_export(id, handle);
    }
}

pub unsafe extern "system" fn get_memory_win32_handle(
    device: vk::Device,
    info: *const vk::MemoryGetWin32HandleInfoKHR<'_>,
    handle: *mut isize,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = next.get_memory_win32_handle else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { get(device, info, handle) };
    if result == vk::Result::SUCCESS && !info.is_null() && !handle.is_null() {
        let value = unsafe { *handle };
        if value != 0 {
            note_exported_memory(
                unsafe { (*info).memory },
                godray_model::vulkan::ExternalHandle {
                    kind: godray_model::vulkan::ExternalHandleKind::Win32,
                    handle_type: unsafe { (*info).handle_type }.as_raw(),
                    value: value as usize as u64,
                },
            );
        }
    }
    result
}

pub unsafe extern "system" fn get_memory_fd(
    device: vk::Device,
    info: *const vk::MemoryGetFdInfoKHR<'_>,
    fd: *mut std::ffi::c_int,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = next.get_memory_fd else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { get(device, info, fd) };
    if result == vk::Result::SUCCESS && !info.is_null() && !fd.is_null() {
        let value = unsafe { *fd };
        if value >= 0 {
            note_exported_memory(
                unsafe { (*info).memory },
                godray_model::vulkan::ExternalHandle {
                    kind: godray_model::vulkan::ExternalHandleKind::Fd,
                    handle_type: unsafe { (*info).handle_type }.as_raw(),
                    value: value as u64,
                },
            );
        }
    }
    result
}

pub unsafe extern "system" fn get_memory_remote_address(
    device: vk::Device,
    info: *const vk::MemoryGetRemoteAddressInfoNV<'_>,
    address: *mut std::ffi::c_void,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = next.get_memory_remote_address else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    unsafe { get(device, info, address) }
}

fn dedicated_target(p_next: *const std::ffi::c_void) -> Option<DedicatedMemory> {
    if let Some(pointer) = unsafe {
        crate::layer::ffi::chain_find::<
            godray_model::vulkan::tensor::MemoryDedicatedAllocateInfoTensorArm,
        >(
            p_next,
            godray_model::vulkan::tensor::STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO_TENSOR_ARM,
        )
    } {
        let tensor = unsafe { (*pointer).tensor };
        if tensor != 0 && state::object_known_shared(ObjectKind::Tensor, tensor as usize) {
            return Some(DedicatedMemory::Tensor(state::object_id_of(
                ObjectKind::Tensor,
                tensor as usize,
            )));
        }
        return None;
    }
    let pointer = unsafe {
        crate::layer::ffi::chain_find::<vk::MemoryDedicatedAllocateInfo<'_>>(
            p_next,
            vk::StructureType::MEMORY_DEDICATED_ALLOCATE_INFO.as_raw(),
        )
    }?;
    let dedicated = unsafe { &*pointer };
    let candidate = if dedicated.buffer.as_raw() != 0 {
        Some((ObjectKind::Buffer, handle_of(dedicated.buffer)))
    } else if dedicated.image.as_raw() != 0 {
        Some((ObjectKind::Image, handle_of(dedicated.image)))
    } else {
        None
    }?;
    state::object_known_shared(candidate.0, candidate.1).then(|| match candidate.0 {
        ObjectKind::Buffer => {
            DedicatedMemory::Buffer(state::object_id_of(candidate.0, candidate.1))
        }
        _ => DedicatedMemory::Image(state::object_id_of(candidate.0, candidate.1)),
    })
}

pub unsafe extern "system" fn free_memory(
    device: vk::Device,
    memory: vk::DeviceMemory,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    state::settle_memory(handle_of(memory));
    let memory_id = state::tables()
        .handles()
        .id(ObjectKind::Memory, handle_of(memory));
    let sweep = if let Some(id) = memory_id {
        let sweep = crate::layer::hostwrite::finish_memory(id);
        crate::layer::hostpointer::unregister(id);
        crate::layer::android::unregister_import(id);
        sweep
    } else {
        crate::layer::watch::Sweep::empty()
    };
    {
        let mut table = state::tables().memory_maps_write();
        unsafe { (next.free_memory)(device, memory, allocator) };
        state::forget_memory_map_locked(&mut table, memory);
    }
    if !sweep.is_empty() {
        let _order = crate::layer::order::submission_order();
        state::layer().commit_sweep(sweep);
    }
    if state::object_known_shared(ObjectKind::Memory, handle_of(memory)) {
        let id = state::object_id_of(ObjectKind::Memory, handle_of(memory));
        state::forget_memory_writes_shared(id);
        crate::layer::writerproof::forget(id);
        tables()
            .memory_objects
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&id);
    }
    state::destroy_object_shared(ObjectKind::Memory, handle_of(memory));
}

pub unsafe extern "system" fn bind_buffer_memory(
    device: vk::Device,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    offset: vk::DeviceSize,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(bind) = next.bind_buffer_memory else {
        return vk::Result::ERROR_FEATURE_NOT_PRESENT;
    };
    let result = unsafe { bind(device, buffer, memory, offset) };
    if result != vk::Result::SUCCESS {
        return result;
    }
    let bound = buffer;
    let buffer_id = state::object_id_of(ObjectKind::Buffer, handle_of(buffer));
    let memory_id = state::object_id_of(ObjectKind::Memory, handle_of(memory));
    note_bda_binding(buffer_id, memory_id);
    if !state::tables().capturing() {
        return result;
    }
    let size = buffer_memory_size(&next, device, buffer);
    state::bind_memory_shared(buffer_id, memory_id, offset, size);
    audit_android_buffer(buffer_id, memory_id);
    state::probe_buffer_address_shared(device, bound);
    result
}

fn note_bda_binding(buffer: godray_core::ObjectId, memory: godray_core::ObjectId) {
    let usage = match state::object_clone_of(buffer) {
        Some(Object::Buffer(object)) => object.usage,
        _ => 0,
    };
    if usage & u64::from(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS.as_raw()) != 0 {
        crate::layer::writerproof::note_bda_binding(memory);
    }
}

pub unsafe extern "system" fn bind_image_memory(
    device: vk::Device,
    image: vk::Image,
    memory: vk::DeviceMemory,
    offset: vk::DeviceSize,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(bind) = next.bind_image_memory else {
        return vk::Result::ERROR_FEATURE_NOT_PRESENT;
    };
    let result = unsafe { bind(device, image, memory, offset) };
    if result != vk::Result::SUCCESS {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let size = image_memory_size(&next, device, image);
    let image = state::object_id_of(ObjectKind::Image, handle_of(image));
    let memory = state::object_id_of(ObjectKind::Memory, handle_of(memory));
    state::bind_memory_shared(image, memory, offset, size);
    let android = crate::layer::android::import_of_memory(memory);
    state::set_image_android_shared(image, android);
    audit_android_image(image, android);
    state::probe_linear_image_shared(device, image);
    result
}

fn audit_android_buffer(buffer: ObjectId, memory: ObjectId) {
    let Some(Object::Buffer(model)) = state::object_clone_of(buffer) else {
        return;
    };
    if model.external_handle_types & godray_model::vulkan::ANDROID_HARDWARE_BUFFER_HANDLE_TYPE == 0
        || state::buffer_transfer_readable_shared(buffer)
    {
        return;
    }
    if crate::layer::android::import_of_memory(memory).is_some_and(|import| import.readable) {
        return;
    }
    state::blocker_now(format!(
        "buffer #{buffer} is backed by an Android hardware buffer that has neither transfer source usage nor CPU read access, so godray cannot capture its content for migration and the capture is marked unsupported"
    ));
}

fn audit_android_image(image: ObjectId, android: Option<crate::layer::android::AndroidImport>) {
    let Some(Object::Image(model)) = state::object_clone_of(image) else {
        return;
    };
    if model.migration_sampled {
        return;
    }
    if let Some(external) = model.external_format
        && model.migration_format.is_some()
    {
        match android {
            Some(import) if import.readable => {}
            Some(_) => state::blocker_now(format!(
                "image #{image} uses VkExternalFormatANDROID format {external} on an Android hardware buffer without CPU read usage, so godray has no route to capture its content for migration and the capture is marked unsupported"
            )),
            None => state::blocker_now(format!(
                "image #{image} uses VkExternalFormatANDROID format {external} on memory that is not an imported Android hardware buffer, so godray cannot migrate its content and the capture is marked unsupported"
            )),
        }
    } else if model.external_handle_types
        & godray_model::vulkan::ANDROID_HARDWARE_BUFFER_HANDLE_TYPE
        != 0
        && !state::image_transfer_readable_shared(image)
        && android.is_none_or(|import| !import.readable)
    {
        state::blocker_now(format!(
            "image #{image} is backed by an Android hardware buffer that has neither transfer source usage nor CPU read access, so godray cannot capture its content for migration and the capture is marked unsupported"
        ));
    }
}

pub unsafe extern "system" fn bind_buffer_memory2(
    device: vk::Device,
    bind_count: u32,
    binds: *const vk::BindBufferMemoryInfo<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(bind_all) = next.bind_buffer_memory2 else {
        return vk::Result::ERROR_FEATURE_NOT_PRESENT;
    };
    let result = unsafe { bind_all(device, bind_count, binds) };
    if result != vk::Result::SUCCESS || binds.is_null() {
        return result;
    }
    let binds = unsafe { std::slice::from_raw_parts(binds, bind_count as usize) };
    for bind in binds {
        let buffer = state::object_id_of(ObjectKind::Buffer, handle_of(bind.buffer));
        let memory = state::object_id_of(ObjectKind::Memory, handle_of(bind.memory));
        note_bda_binding(buffer, memory);
        if !state::tables().capturing() {
            continue;
        }
        let size = buffer_memory_size(&next, device, bind.buffer);
        state::bind_memory_shared(buffer, memory, bind.memory_offset, size);
        state::set_memory_group_shared(buffer, buffer_memory_device_group(bind.p_next));
        audit_android_buffer(buffer, memory);
        state::probe_buffer_address_shared(device, bind.buffer);
    }
    result
}

pub unsafe extern "system" fn bind_image_memory2(
    device: vk::Device,
    bind_count: u32,
    binds: *const vk::BindImageMemoryInfo<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(bind_all) = next.bind_image_memory2 else {
        return vk::Result::ERROR_FEATURE_NOT_PRESENT;
    };
    let result = unsafe { bind_all(device, bind_count, binds) };
    if result != vk::Result::SUCCESS || binds.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let binds = unsafe { std::slice::from_raw_parts(binds, bind_count as usize) };
    for bind in binds {
        let size = image_memory_size(&next, device, bind.image);
        let image = state::object_id_of(ObjectKind::Image, handle_of(bind.image));
        let memory = state::object_id_of(ObjectKind::Memory, handle_of(bind.memory));
        state::bind_memory_shared(image, memory, bind.memory_offset, size);
        state::set_memory_group_shared(image, image_memory_device_group(bind.p_next));
        let android = crate::layer::android::import_of_memory(memory);
        state::set_image_android_shared(image, android);
        audit_android_image(image, android);
        state::probe_linear_image_shared(device, image);
    }
    result
}

fn buffer_memory_device_group(
    p_next: *const std::ffi::c_void,
) -> Option<godray_model::vulkan::MemoryDeviceGroup> {
    let pointer = unsafe {
        crate::layer::ffi::chain_find::<vk::BindBufferMemoryDeviceGroupInfo<'_>>(
            p_next,
            vk::StructureType::BIND_BUFFER_MEMORY_DEVICE_GROUP_INFO.as_raw(),
        )
    }?;
    let info = unsafe { &*pointer };
    let device_indices = if info.device_index_count == 0 {
        Vec::new()
    } else if info.p_device_indices.is_null() {
        state::blocker_now(
            "vkBindBufferMemory2 carried VkBindBufferMemoryDeviceGroupInfo with a null device index array, so the capture is marked unsupported"
                .to_owned(),
        );
        return None;
    } else {
        unsafe {
            std::slice::from_raw_parts(info.p_device_indices, info.device_index_count as usize)
        }
        .to_vec()
    };
    Some(godray_model::vulkan::MemoryDeviceGroup {
        device_indices,
        split_regions: Vec::new(),
    })
}

fn image_memory_device_group(
    p_next: *const std::ffi::c_void,
) -> Option<godray_model::vulkan::MemoryDeviceGroup> {
    let pointer = unsafe {
        crate::layer::ffi::chain_find::<vk::BindImageMemoryDeviceGroupInfo<'_>>(
            p_next,
            vk::StructureType::BIND_IMAGE_MEMORY_DEVICE_GROUP_INFO.as_raw(),
        )
    }?;
    let info = unsafe { &*pointer };
    let device_indices = if info.device_index_count == 0 {
        Vec::new()
    } else if info.p_device_indices.is_null() {
        state::blocker_now(
            "vkBindImageMemory2 carried VkBindImageMemoryDeviceGroupInfo with a null device index array, so the capture is marked unsupported"
                .to_owned(),
        );
        return None;
    } else {
        unsafe {
            std::slice::from_raw_parts(info.p_device_indices, info.device_index_count as usize)
        }
        .to_vec()
    };
    let split_regions = if info.split_instance_bind_region_count == 0 {
        Vec::new()
    } else if info.p_split_instance_bind_regions.is_null() {
        state::blocker_now(
            "vkBindImageMemory2 carried VkBindImageMemoryDeviceGroupInfo with a null split instance bind region array, so the capture is marked unsupported"
                .to_owned(),
        );
        return None;
    } else {
        unsafe {
            std::slice::from_raw_parts(
                info.p_split_instance_bind_regions,
                info.split_instance_bind_region_count as usize,
            )
        }
        .iter()
        .map(|region| godray_model::vulkan::Rect {
            offset: [region.offset.x, region.offset.y],
            extent: [region.extent.width, region.extent.height],
        })
        .collect()
    };
    Some(godray_model::vulkan::MemoryDeviceGroup {
        device_indices,
        split_regions,
    })
}

pub unsafe extern "system" fn map_memory(
    device: vk::Device,
    memory: vk::DeviceMemory,
    offset: vk::DeviceSize,
    size: vk::DeviceSize,
    flags: vk::MemoryMapFlags,
    data: *mut *mut std::ffi::c_void,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.map_memory)(device, memory, offset, size, flags, data) };
    if result == vk::Result::SUCCESS && !data.is_null() && state::tables().capturing() {
        let effective = state::record_memory_map(memory, offset, size, unsafe { *data });
        unsafe {
            *data = effective;
        }
    }
    result
}

pub unsafe extern "system" fn map_memory2(
    device: vk::Device,
    info: *const vk::MemoryMapInfoKHR<'_>,
    data: *mut *mut std::ffi::c_void,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(map) = next.map_memory2 else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { map(device, info, data) };
    if result != vk::Result::SUCCESS || info.is_null() || data.is_null() {
        return result;
    }
    if state::tables().capturing() {
        let info = unsafe { &*info };
        let effective =
            state::record_memory_map(info.memory, info.offset, info.size, unsafe { *data });
        unsafe {
            *data = effective;
        }
    }
    result
}

pub unsafe extern "system" fn unmap_memory(device: vk::Device, memory: vk::DeviceMemory) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    finish_unmap(device, memory, |device, memory| unsafe {
        (next.unmap_memory)(device, memory)
    });
}

fn finish_unmap(
    device: vk::Device,
    memory: vk::DeviceMemory,
    driver: impl FnOnce(vk::Device, vk::DeviceMemory),
) {
    let sweep = if let Some(id) = state::tables()
        .handles()
        .id(ObjectKind::Memory, handle_of(memory))
    {
        crate::layer::hostwrite::finish_memory(id)
    } else {
        crate::layer::watch::Sweep::empty()
    };
    {
        let mut table = state::tables().memory_maps_write();
        driver(device, memory);
        if state::tables().capturing() {
            state::forget_memory_map_locked(&mut table, memory);
        }
    }
    if !sweep.is_empty() {
        let _order = crate::layer::order::submission_order();
        state::layer().commit_sweep(sweep);
    }
}

pub unsafe extern "system" fn unmap_memory2(
    device: vk::Device,
    info: *const vk::MemoryUnmapInfoKHR<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(unmap) = next.unmap_memory2 else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    if info.is_null() {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    }
    let memory = unsafe { (*info).memory };
    let sweep = if let Some(id) = state::tables()
        .handles()
        .id(ObjectKind::Memory, handle_of(memory))
    {
        crate::layer::hostwrite::finish_memory(id)
    } else {
        crate::layer::watch::Sweep::empty()
    };
    let result = unsafe { unmap(device, info) };
    if result == vk::Result::SUCCESS && state::tables().capturing() {
        let mut table = state::tables().memory_maps_write();
        state::forget_memory_map_locked(&mut table, memory);
    }
    if !sweep.is_empty() {
        let _order = crate::layer::order::submission_order();
        state::layer().commit_sweep(sweep);
    }
    result
}

pub unsafe extern "system" fn flush_mapped_memory_ranges(
    device: vk::Device,
    count: u32,
    ranges: *const vk::MappedMemoryRange<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    if !ranges.is_null() && count != 0 {
        let _order = crate::layer::order::submission_order();
        state::layer().scan_watches();
    }
    unsafe { (next.flush_mapped_memory_ranges)(device, count, ranges) }
}

pub unsafe extern "system" fn invalidate_mapped_memory_ranges(
    device: vk::Device,
    count: u32,
    ranges: *const vk::MappedMemoryRange<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.invalidate_mapped_memory_ranges)(device, count, ranges) };
    if result != vk::Result::SUCCESS || ranges.is_null() || count == 0 {
        return result;
    }
    let _order = crate::layer::order::submission_order();
    state::layer().scan_watches();
    result
}

pub unsafe extern "system" fn create_semaphore(
    device: vk::Device,
    create_info: *const vk::SemaphoreCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    semaphore: *mut vk::Semaphore,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.create_semaphore)(device, create_info, allocator, semaphore) };
    if result != vk::Result::SUCCESS || semaphore.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let timeline = translate::timeline_value(unsafe { &*create_info });
    let object = Object::Semaphore(Semaphore {
        timeline: timeline.is_some(),
        initial_value: timeline.unwrap_or(0),
    });
    state::register_object_shared(
        device,
        ObjectKind::Semaphore,
        handle_of(unsafe { *semaphore }),
        object,
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_semaphore(
    device: vk::Device,
    semaphore: vk::Semaphore,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_semaphore)(device, semaphore, allocator) };
    state::destroy_object_shared(ObjectKind::Semaphore, handle_of(semaphore));
}

pub unsafe extern "system" fn create_command_pool(
    device: vk::Device,
    create_info: *const vk::CommandPoolCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    command_pool: *mut vk::CommandPool,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result =
        unsafe { (next.create_command_pool)(device, create_info, allocator, command_pool) };
    if result != vk::Result::SUCCESS || command_pool.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    state::register_object_shared(
        device,
        ObjectKind::CommandPool,
        handle_of(unsafe { *command_pool }),
        Object::CommandPool(CommandPool {
            flags: info.flags.as_raw(),
            queue_family: info.queue_family_index,
        }),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_command_pool(
    device: vk::Device,
    command_pool: vk::CommandPool,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_command_pool)(device, command_pool, allocator) };
    state::destroy_command_pool_shared(handle_of(command_pool));
}

#[repr(C)]
struct QueryPoolPerformanceCreateInfoKhr {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    queue_family_index: u32,
    counter_index_count: u32,
    p_counter_indices: *const u32,
}

const STRUCTURE_TYPE_QUERY_POOL_PERFORMANCE_CREATE_INFO_KHR: i32 = 1_000_116_002;

fn fetch_performance_counters(
    device: vk::Device,
    queue_family_index: u32,
    indices: &[u32],
) -> (Vec<godray_model::vulkan::PerformanceCounter>, Option<u32>) {
    let mut passes = None;
    let physical = state::physical_device_of_shared(device);
    let next = physical
        .and_then(state::instance_for_physical_device)
        .and_then(state::instance_next);
    if let (Some(physical), Some(next)) = (physical, next) {
        let mut out = Vec::with_capacity(indices.len());
        let mut enumerated = Vec::new();
        let mut enumerate_failed = false;
        if let Some(call) =
            next.enumerate_physical_device_queue_family_performance_query_counters_khr
        {
            let mut count = 0u32;
            let result = unsafe {
                call(
                    physical,
                    queue_family_index,
                    &mut count,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if result == vk::Result::SUCCESS && count != 0 {
                let mut counters = vec![vk::PerformanceCounterKHR::default(); count as usize];
                let mut descriptions =
                    vec![vk::PerformanceCounterDescriptionKHR::default(); count as usize];
                let result = unsafe {
                    call(
                        physical,
                        queue_family_index,
                        &mut count,
                        counters.as_mut_ptr(),
                        descriptions.as_mut_ptr(),
                    )
                };
                if result == vk::Result::SUCCESS {
                    counters.truncate(count as usize);
                    descriptions.truncate(count as usize);
                    enumerated.extend(counters.into_iter().zip(descriptions).enumerate().map(
                        |(index, (counter, description))| {
                            godray_model::vulkan::PerformanceCounter {
                                index: index as u32,
                                name: description
                                    .name_as_c_str()
                                    .map(|name| name.to_string_lossy().into_owned())
                                    .unwrap_or_else(|_| format!("performance counter {index}")),
                                category: description
                                    .category_as_c_str()
                                    .map(|category| category.to_string_lossy().into_owned())
                                    .unwrap_or_default(),
                                description: description
                                    .description_as_c_str()
                                    .map(|text| text.to_string_lossy().into_owned())
                                    .unwrap_or_default(),
                                unit: counter.unit.as_raw() as u32,
                                scope: counter.scope.as_raw() as u32,
                                storage: counter.storage.as_raw() as u32,
                            }
                        },
                    ));
                } else {
                    enumerate_failed = true;
                }
            } else {
                enumerate_failed = result != vk::Result::SUCCESS;
            }
        } else {
            enumerate_failed = true;
        }
        if enumerate_failed && !indices.is_empty() {
            state::warning_now(format!(
                "performance counters of queue family {queue_family_index} could not be enumerated, so the query pool falls back to index names and 64-bit storage"
            ));
        }
        for &index in indices {
            if let Some(counter) = enumerated.iter().find(|counter| counter.index == index) {
                out.push(counter.clone());
            } else {
                if !enumerate_failed {
                    state::warning_now(format!(
                        "performance counter index {index} of queue family {queue_family_index} was not reported by the driver"
                    ));
                }
                out.push(godray_model::vulkan::PerformanceCounter {
                    index,
                    name: format!("performance counter {index}"),
                    category: String::new(),
                    description: String::new(),
                    unit: 0,
                    scope: 0,
                    storage: godray_model::vulkan::query::PERFORMANCE_COUNTER_STORAGE_UINT64,
                });
            }
        }
        if let Some(call) = next.get_physical_device_queue_family_performance_query_passes_khr {
            let info = vk::QueryPoolPerformanceCreateInfoKHR::default()
                .queue_family_index(queue_family_index)
                .counter_indices(indices);
            let mut value = 0u32;
            unsafe { call(physical, &info, &mut value) };
            if value != 0 {
                passes = Some(value);
            } else if !indices.is_empty() {
                state::warning_now(format!(
                    "performance query passes of queue family {queue_family_index} were reported as zero"
                ));
            }
        } else if !indices.is_empty() {
            state::warning_now(format!(
                "performance query passes of queue family {queue_family_index} could not be determined because the extension entry point is unavailable"
            ));
        }
        return (out, passes);
    }
    if !indices.is_empty() {
        state::warning_now(format!(
            "performance counters of queue family {queue_family_index} could not be queried from the device, so the query pool falls back to index names and 64-bit storage"
        ));
    }
    (
        indices
            .iter()
            .map(|&index| godray_model::vulkan::PerformanceCounter {
                index,
                name: format!("performance counter {index}"),
                category: String::new(),
                description: String::new(),
                unit: 0,
                scope: 0,
                storage: godray_model::vulkan::query::PERFORMANCE_COUNTER_STORAGE_UINT64,
            })
            .collect(),
        passes,
    )
}

pub unsafe extern "system" fn create_query_pool(
    device: vk::Device,
    create_info: *const vk::QueryPoolCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    query_pool: *mut vk::QueryPool,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.create_query_pool)(device, create_info, allocator, query_pool) };
    if result != vk::Result::SUCCESS || query_pool.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    let kind = match info.query_type.as_raw() {
        raw if raw == vk::QueryType::OCCLUSION.as_raw() => QueryKind::Occlusion,
        raw if raw == vk::QueryType::PIPELINE_STATISTICS.as_raw() => QueryKind::PipelineStatistics,
        raw if raw == vk::QueryType::TIMESTAMP.as_raw() => QueryKind::Timestamp,
        raw if raw == godray_model::vulkan::QUERY_TYPE_TIME_ELAPSED_QCOM as i32 => {
            QueryKind::TimeElapsed
        }
        raw if raw == vk::QueryType::TRANSFORM_FEEDBACK_STREAM_EXT.as_raw() => {
            QueryKind::TransformFeedback
        }
        raw if raw == vk::QueryType::PERFORMANCE_QUERY_KHR.as_raw() => QueryKind::Performance,
        raw if raw == vk::QueryType::VIDEO_ENCODE_FEEDBACK_KHR.as_raw() => {
            QueryKind::VideoEncodeFeedback
        }
        raw if raw == vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR.as_raw()
            || raw == vk::QueryType::ACCELERATION_STRUCTURE_SERIALIZATION_SIZE_KHR.as_raw()
            || raw == vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_NV.as_raw()
            || raw
                == vk::QueryType::ACCELERATION_STRUCTURE_SERIALIZATION_BOTTOM_LEVEL_POINTERS_KHR
                    .as_raw()
            || raw == vk::QueryType::ACCELERATION_STRUCTURE_SIZE_KHR.as_raw()
            || raw == vk::QueryType::MICROMAP_SERIALIZATION_SIZE_EXT.as_raw()
            || raw == vk::QueryType::MICROMAP_COMPACTED_SIZE_EXT.as_raw() =>
        {
            QueryKind::AccelerationStructureProperties
        }
        _ => QueryKind::Other,
    };
    let mut performance_counters = Vec::new();
    let mut performance_queue_family = None;
    let mut performance_passes = None;
    let (video_profile, video_encode_feedback, video_encode_per_partition_feedback) = if kind
        == QueryKind::VideoEncodeFeedback
    {
        let Some(captured) =
            (unsafe { crate::layer::video::capture_video_encode_feedback_query_pool(info) })
        else {
            return result;
        };
        (
            Some(captured.profile),
            Some(captured.encode_feedback_flags),
            captured.per_partition_feedback,
        )
    } else if kind == QueryKind::Performance {
        let performance = unsafe {
            crate::layer::ffi::chain_find::<QueryPoolPerformanceCreateInfoKhr>(
                info.p_next.cast(),
                STRUCTURE_TYPE_QUERY_POOL_PERFORMANCE_CREATE_INFO_KHR,
            )
        };
        if let Some(performance) = performance {
            let performance = unsafe { &*performance };
            if performance.counter_index_count != 0 && !performance.p_counter_indices.is_null() {
                let indices = unsafe {
                    std::slice::from_raw_parts(
                        performance.p_counter_indices,
                        performance.counter_index_count as usize,
                    )
                }
                .to_vec();
                let (counters, passes) =
                    fetch_performance_counters(device, performance.queue_family_index, &indices);
                performance_counters = counters;
                performance_queue_family = Some(performance.queue_family_index);
                performance_passes = passes;
            }
        }
        (None, None, None)
    } else {
        crate::layer::translate::unmodeled_chain("vkCreateQueryPool", info.p_next, &[]);
        (None, None, None)
    };
    state::register_object_shared(
        device,
        ObjectKind::QueryPool,
        handle_of(unsafe { *query_pool }),
        Object::QueryPool(godray_model::vulkan::QueryPool {
            kind,
            query_type: info.query_type.as_raw() as u32,
            count: info.query_count,
            statistics: info.pipeline_statistics.as_raw(),
            flags: info.flags.as_raw(),
            video_profile,
            video_encode_feedback,
            video_encode_per_partition_feedback,
            performance_counters,
            performance_queue_family,
            performance_passes,
        }),
        ResourceEntry::Pool {
            device: device.as_raw() as usize,
        },
    );
    result
}

pub unsafe extern "system" fn destroy_query_pool(
    device: vk::Device,
    query_pool: vk::QueryPool,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_query_pool)(device, query_pool, allocator) };
    state::destroy_object_shared(ObjectKind::QueryPool, handle_of(query_pool));
}

pub unsafe extern "system" fn get_query_pool_results(
    device: vk::Device,
    query_pool: vk::QueryPool,
    first: u32,
    count: u32,
    data_size: usize,
    data: *mut std::ffi::c_void,
    stride: vk::DeviceSize,
    flags: vk::QueryResultFlags,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe {
        (next.get_query_pool_results)(
            device, query_pool, first, count, data_size, data, stride, flags,
        )
    };
    if !state::tables().capturing() || count == 0 {
        return result;
    }
    if result != vk::Result::SUCCESS && result != vk::Result::NOT_READY {
        state::warning_now(format!(
            "vkGetQueryPoolResults of query pool 0x{:x} returned {result:?}, so the results of queries {first}..{} were not recorded",
            query_pool.as_raw(),
            first.saturating_add(count)
        ));
        return result;
    }
    if data.is_null() {
        state::warning_now(format!(
            "vkGetQueryPoolResults of query pool 0x{:x} wrote the results of queries {first}..{} to a null pointer, so nothing was recorded",
            query_pool.as_raw(),
            first.saturating_add(count)
        ));
        return result;
    }
    if stride == 0 && count > 1 {
        state::warning_now(format!(
            "vkGetQueryPoolResults of query pool 0x{:x} read {count} results starting at query {first} with stride 0, which cannot hold more than one result, so nothing was recorded",
            query_pool.as_raw()
        ));
        return result;
    }
    let availability = flags.contains(vk::QueryResultFlags::WITH_AVAILABILITY)
        || flags.contains(vk::QueryResultFlags::WITH_STATUS_KHR);
    if result == vk::Result::NOT_READY && !availability {
        return result;
    }
    let id = state::object_id_of(ObjectKind::QueryPool, handle_of(query_pool));
    let partition_layout = match state::object_clone_of(id) {
        Some(Object::QueryPool(pool)) if pool.partition_capacity() != 0 => {
            let availability = flags.contains(vk::QueryResultFlags::WITH_AVAILABILITY)
                || flags.contains(vk::QueryResultFlags::WITH_STATUS_KHR);
            Some(pool.result_layout(flags.contains(vk::QueryResultFlags::TYPE_64), availability))
        }
        _ => None,
    };
    if let Some(layout) = partition_layout {
        let Some((bytes, words)) = u64::from(count)
            .checked_mul(layout.slot())
            .and_then(|total| usize::try_from(total).ok())
            .and_then(|bytes| bytes.checked_add(7).map(|rounded| (bytes, rounded / 8)))
        else {
            state::warning_now(format!(
                "vkGetQueryPoolResults of query pool 0x{:x} could not be re-read into a clean buffer for per-partition feedback because the result size does not fit the host address space, so the results of queries {first}..{} were not recorded",
                query_pool.as_raw(),
                first.saturating_add(count)
            ));
            return result;
        };
        let mut scratch = Vec::new();
        if scratch.try_reserve_exact(words).is_err() {
            state::warning_now(format!(
                "vkGetQueryPoolResults of query pool 0x{:x} could not be re-read into a clean buffer for per-partition feedback because the host could not allocate {bytes} bytes, so the results of queries {first}..{} were not recorded",
                query_pool.as_raw(),
                first.saturating_add(count)
            ));
            return result;
        }
        scratch.resize(words, 0u64);
        let scratch_result = unsafe {
            (next.get_query_pool_results)(
                device,
                query_pool,
                first,
                count,
                bytes,
                scratch.as_mut_ptr().cast(),
                layout.slot(),
                flags,
            )
        };
        if !matches!(scratch_result, vk::Result::SUCCESS | vk::Result::NOT_READY) {
            state::warning_now(format!(
                "vkGetQueryPoolResults of query pool 0x{:x} returned {scratch_result:?} when re-reading per-partition feedback into a clean buffer, so the results of queries {first}..{} were not recorded",
                query_pool.as_raw(),
                first.saturating_add(count)
            ));
            return result;
        }
        let mut layer = state::layer();
        layer.record_query_results(
            id,
            device.as_raw() as usize,
            first,
            count,
            bytes,
            scratch.as_mut_ptr().cast(),
            layout.slot(),
            flags,
        );
    } else {
        let mut layer = state::layer();
        layer.record_query_results(
            id,
            device.as_raw() as usize,
            first,
            count,
            data_size,
            data,
            stride,
            flags,
        );
    }
    result
}

pub unsafe extern "system" fn create_event(
    device: vk::Device,
    create_info: *const vk::EventCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    event: *mut vk::Event,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.create_event)(device, create_info, allocator, event) };
    if result != vk::Result::SUCCESS || event.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let flags = if create_info.is_null() {
        0
    } else {
        unsafe { (*create_info).flags.as_raw() }
    };
    state::register_object_shared(
        device,
        ObjectKind::Event,
        handle_of(unsafe { *event }),
        Object::Event(godray_model::vulkan::EventObject { flags }),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_event(
    device: vk::Device,
    event: vk::Event,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    unsafe { (next.destroy_event)(device, event, allocator) };
    state::destroy_object_shared(ObjectKind::Event, handle_of(event));
}

pub unsafe extern "system" fn create_acceleration_structure(
    device: vk::Device,
    create_info: *const vk::AccelerationStructureCreateInfoKHR<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    structure: *mut vk::AccelerationStructureKHR,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_acceleration_structure,
        "vkCreateAccelerationStructureKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, structure) };
    if result != vk::Result::SUCCESS || structure.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let created = unsafe { *structure };
    let object =
        Object::AccelerationStructure(translate::acceleration_structure(unsafe { &*create_info }));
    state::register_object_shared(
        device,
        ObjectKind::AccelerationStructure,
        handle_of(created),
        object,
        ResourceEntry::Other,
    );
    let info =
        vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(created);
    unsafe { get_acceleration_structure_device_address(device, &info) };
    result
}

pub unsafe extern "system" fn create_acceleration_structure2(
    device: vk::Device,
    create_info: *const crate::layer::address::AccelerationStructureCreateInfo2,
    allocator: *const vk::AllocationCallbacks<'_>,
    structure: *mut vk::AccelerationStructureKHR,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_acceleration_structure2,
        "vkCreateAccelerationStructure2KHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, structure) };
    if result != vk::Result::SUCCESS || structure.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let created = unsafe { *structure };
    let info = unsafe { &*create_info };
    let slice = crate::layer::emit::transfer::resolve_slice(
        info.address_range.address,
        "vkCreateAccelerationStructure2KHR",
    );
    let (backing, backing_offset) = match slice {
        Some(slice) if slice.buffer.is_none() => (None, 0),
        Some(slice) => (Some(slice.buffer), slice.offset),
        None => (None, 0),
    };
    let object = Object::AccelerationStructure(godray_model::vulkan::AccelerationStructure {
        kind: info.ty.as_raw() as u32,
        size: info.address_range.size,
        flags: info.create_flags.as_raw(),
        device_address: 0,
        backing,
        backing_offset,
        nv: None,
    });
    state::register_object_shared(
        device,
        ObjectKind::AccelerationStructure,
        handle_of(created),
        object,
        ResourceEntry::Other,
    );
    let info =
        vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(created);
    unsafe { get_acceleration_structure_device_address(device, &info) };
    result
}

pub unsafe extern "system" fn create_acceleration_structure_nv(
    device: vk::Device,
    create_info: *const vk::AccelerationStructureCreateInfoNV<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    structure: *mut vk::AccelerationStructureNV,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_acceleration_structure_nv,
        "vkCreateAccelerationStructureNV",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, structure) };
    if result != vk::Result::SUCCESS || structure.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let created = unsafe { *structure };
    let object = Object::AccelerationStructure(translate::acceleration_structure_nv(unsafe {
        &*create_info
    }));
    state::register_object_shared(
        device,
        ObjectKind::AccelerationStructure,
        handle_of(created),
        object,
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_acceleration_structure_nv(
    device: vk::Device,
    structure: vk::AccelerationStructureNV,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_acceleration_structure_nv,
        "vkDestroyAccelerationStructureNV",
    ) else {
        return;
    };
    unsafe { destroy(device, structure, allocator) };
    state::destroy_object_shared(ObjectKind::AccelerationStructure, handle_of(structure));
}

pub unsafe extern "system" fn get_acceleration_structure_memory_requirements_nv(
    device: vk::Device,
    info: *const vk::AccelerationStructureMemoryRequirementsInfoNV<'_>,
    requirements: *mut vk::MemoryRequirements2KHR<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(query) = state::next_function(
        next.get_acceleration_structure_memory_requirements_nv,
        "vkGetAccelerationStructureMemoryRequirementsNV",
    ) else {
        return;
    };
    unsafe { query(device, info, requirements) };
    if !state::tables().capturing() || info.is_null() || requirements.is_null() {
        return;
    }
    let info = unsafe { &*info };
    if info.acceleration_structure.is_null()
        || info.ty != vk::AccelerationStructureMemoryRequirementsTypeNV::OBJECT
    {
        return;
    }
    let id = state::object_id_of(
        ObjectKind::AccelerationStructure,
        handle_of(info.acceleration_structure),
    );
    if id.is_none() {
        return;
    }
    let size = unsafe { (*requirements).memory_requirements.size };
    state::set_acceleration_structure_size_shared(id, size);
}

pub unsafe extern "system" fn bind_acceleration_structure_memory_nv(
    device: vk::Device,
    bind_count: u32,
    bind_infos: *const vk::BindAccelerationStructureMemoryInfoNV<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(bind) = state::next_function(
        next.bind_acceleration_structure_memory_nv,
        "vkBindAccelerationStructureMemoryNV",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { bind(device, bind_count, bind_infos) };
    if result != vk::Result::SUCCESS || !state::tables().capturing() || bind_infos.is_null() {
        return result;
    }
    let infos = unsafe { std::slice::from_raw_parts(bind_infos, bind_count as usize) };
    for info in infos {
        if info.acceleration_structure.is_null() || info.memory.is_null() {
            continue;
        }
        let structure = state::object_id_of(
            ObjectKind::AccelerationStructure,
            handle_of(info.acceleration_structure),
        );
        let memory = state::object_id_of(ObjectKind::Memory, handle_of(info.memory));
        if structure.is_none() || memory.is_none() {
            continue;
        }
        let size = match state::object_clone_of(structure) {
            Some(Object::AccelerationStructure(object)) => object.size,
            _ => 0,
        };
        state::bind_memory_shared(structure, memory, info.memory_offset, size);
    }
    result
}

pub unsafe extern "system" fn get_acceleration_structure_handle_nv(
    device: vk::Device,
    structure: vk::AccelerationStructureNV,
    data_size: usize,
    data: *mut std::ffi::c_void,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(handle_of_structure) = state::next_function(
        next.get_acceleration_structure_handle_nv,
        "vkGetAccelerationStructureHandleNV",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { handle_of_structure(device, structure, data_size, data) };
    if result != vk::Result::SUCCESS || !state::tables().capturing() || data.is_null() {
        return result;
    }
    let id = state::object_id_of(ObjectKind::AccelerationStructure, handle_of(structure));
    if id.is_none() {
        return result;
    }
    if data_size < std::mem::size_of::<u64>() {
        state::blocker_now(format!(
            "vkGetAccelerationStructureHandleNV wrote a {data_size}-byte handle, which replay cannot relocate as a 64-bit acceleration structure reference"
        ));
        return result;
    }
    let mut bytes = [0u8; 8];
    unsafe { std::ptr::copy_nonoverlapping(data.cast::<u8>(), bytes.as_mut_ptr(), 8) };
    state::set_acceleration_structure_nv_handle_shared(id, u64::from_le_bytes(bytes));
    result
}

pub unsafe extern "system" fn destroy_acceleration_structure(
    device: vk::Device,
    structure: vk::AccelerationStructureKHR,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_acceleration_structure,
        "vkDestroyAccelerationStructureKHR",
    ) else {
        return;
    };
    unsafe { destroy(device, structure, allocator) };
    state::destroy_object_shared(ObjectKind::AccelerationStructure, handle_of(structure));
}

pub unsafe extern "system" fn get_acceleration_structure_device_address(
    device: vk::Device,
    info: *const vk::AccelerationStructureDeviceAddressInfoKHR<'_>,
) -> vk::DeviceAddress {
    let Some(next) = state::device_next(device) else {
        return 0;
    };
    let Some(address_of) = state::next_function(
        next.get_acceleration_structure_device_address,
        "vkGetAccelerationStructureDeviceAddressKHR",
    ) else {
        return 0;
    };
    let address = unsafe { address_of(device, info) };
    let Some(info) = (unsafe { info.as_ref() }) else {
        return address;
    };
    if !state::tables().capturing() || info.acceleration_structure.is_null() {
        return address;
    }
    let id = state::object_id_of(
        ObjectKind::AccelerationStructure,
        handle_of(info.acceleration_structure),
    );
    state::set_acceleration_structure_address_shared(id, address);
    address
}

pub unsafe extern "system" fn create_indirect_commands_layout_ext(
    device: vk::Device,
    info: *const godray_model::vulkan::indirect::IndirectCommandsLayoutCreateInfo,
    allocator: *const std::ffi::c_void,
    layout: *mut u64,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_indirect_commands_layout_ext,
        "vkCreateIndirectCommandsLayoutEXT",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device.as_raw(), info, allocator, layout) };
    if result != vk::Result::SUCCESS.as_raw() || layout.is_null() || info.is_null() {
        return vk::Result::from_raw(result);
    }
    if !state::tables().capturing() {
        return vk::Result::from_raw(result);
    }
    let Some(object) = crate::layer::dgc::layout_create_info(unsafe { &*info }) else {
        return vk::Result::from_raw(result);
    };
    let created = unsafe { *layout };
    state::register_object_shared(
        device,
        ObjectKind::IndirectCommandsLayoutExt,
        usize::try_from(created).unwrap_or(usize::MAX),
        object,
        ResourceEntry::Other,
    );
    vk::Result::from_raw(result)
}

pub unsafe extern "system" fn destroy_indirect_commands_layout_ext(
    device: vk::Device,
    layout: u64,
    allocator: *const std::ffi::c_void,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_indirect_commands_layout_ext,
        "vkDestroyIndirectCommandsLayoutEXT",
    ) else {
        return;
    };
    unsafe { destroy(device.as_raw(), layout, allocator) };
    state::destroy_object_shared(
        ObjectKind::IndirectCommandsLayoutExt,
        usize::try_from(layout).unwrap_or(usize::MAX),
    );
}

pub unsafe extern "system" fn create_indirect_commands_layout_nv(
    device: vk::Device,
    info: *const godray_model::vulkan::indirect::IndirectCommandsLayoutCreateInfoNv,
    allocator: *const std::ffi::c_void,
    layout: *mut u64,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_indirect_commands_layout_nv,
        "vkCreateIndirectCommandsLayoutNV",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device.as_raw(), info, allocator, layout) };
    if result != vk::Result::SUCCESS.as_raw() || layout.is_null() || info.is_null() {
        return vk::Result::from_raw(result);
    }
    if !state::tables().capturing() {
        return vk::Result::from_raw(result);
    }
    let Some(object) = crate::layer::dgc::nv_layout_create_info(unsafe { &*info }) else {
        return vk::Result::from_raw(result);
    };
    let created = unsafe { *layout };
    state::register_object_shared(
        device,
        ObjectKind::IndirectCommandsLayoutNv,
        usize::try_from(created).unwrap_or(usize::MAX),
        object,
        ResourceEntry::Other,
    );
    vk::Result::from_raw(result)
}

pub unsafe extern "system" fn destroy_indirect_commands_layout_nv(
    device: vk::Device,
    layout: u64,
    allocator: *const std::ffi::c_void,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_indirect_commands_layout_nv,
        "vkDestroyIndirectCommandsLayoutNV",
    ) else {
        return;
    };
    unsafe { destroy(device.as_raw(), layout, allocator) };
    state::destroy_object_shared(
        ObjectKind::IndirectCommandsLayoutNv,
        usize::try_from(layout).unwrap_or(usize::MAX),
    );
}

pub unsafe extern "system" fn create_indirect_execution_set_ext(
    device: vk::Device,
    info: *const godray_model::vulkan::indirect::IndirectExecutionSetCreateInfo,
    allocator: *const std::ffi::c_void,
    set: *mut u64,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_indirect_execution_set_ext,
        "vkCreateIndirectExecutionSetEXT",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device.as_raw(), info, allocator, set) };
    if result != vk::Result::SUCCESS.as_raw() || set.is_null() || info.is_null() {
        return vk::Result::from_raw(result);
    }
    if !state::tables().capturing() {
        return vk::Result::from_raw(result);
    }
    let Some(object) = crate::layer::dgc::execution_set_create_info(unsafe { &*info }) else {
        return vk::Result::from_raw(result);
    };
    let created = unsafe { *set };
    state::register_object_shared(
        device,
        ObjectKind::IndirectExecutionSet,
        usize::try_from(created).unwrap_or(usize::MAX),
        object,
        ResourceEntry::Other,
    );
    vk::Result::from_raw(result)
}

pub unsafe extern "system" fn destroy_indirect_execution_set_ext(
    device: vk::Device,
    set: u64,
    allocator: *const std::ffi::c_void,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_indirect_execution_set_ext,
        "vkDestroyIndirectExecutionSetEXT",
    ) else {
        return;
    };
    unsafe { destroy(device.as_raw(), set, allocator) };
    state::destroy_object_shared(
        ObjectKind::IndirectExecutionSet,
        usize::try_from(set).unwrap_or(usize::MAX),
    );
}

pub unsafe extern "system" fn update_indirect_execution_set_pipeline_ext(
    device: vk::Device,
    set: u64,
    count: u32,
    writes: *const godray_model::vulkan::indirect::WriteIndirectExecutionSetPipeline,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(update) = state::next_function(
        next.update_indirect_execution_set_pipeline_ext,
        "vkUpdateIndirectExecutionSetPipelineEXT",
    ) else {
        return;
    };
    unsafe { update(device.as_raw(), set, count, writes) };
    if !state::tables().capturing() || (writes.is_null() && count != 0) {
        return;
    }
    let handle = usize::try_from(set).unwrap_or(usize::MAX);
    let id = if state::object_known_shared(ObjectKind::IndirectExecutionSet, handle) {
        state::object_id_of(ObjectKind::IndirectExecutionSet, handle)
    } else {
        ObjectId::NONE
    };
    if id.is_none() {
        state::blocker_now(
            "vkUpdateIndirectExecutionSetPipelineEXT updated an indirect execution set the capture never created"
                .to_owned(),
        );
        return;
    }
    let writes = if writes.is_null() {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(writes, count as usize) }
    };
    state::update_object_shared(id, |object| {
        if let Object::IndirectExecutionSet(set) = object {
            crate::layer::dgc::update_pipeline_writes(set, writes);
        }
    });
}

pub unsafe extern "system" fn update_indirect_execution_set_shader_ext(
    device: vk::Device,
    set: u64,
    count: u32,
    writes: *const godray_model::vulkan::indirect::WriteIndirectExecutionSetShader,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(update) = state::next_function(
        next.update_indirect_execution_set_shader_ext,
        "vkUpdateIndirectExecutionSetShaderEXT",
    ) else {
        return;
    };
    unsafe { update(device.as_raw(), set, count, writes) };
    if !state::tables().capturing() || (writes.is_null() && count != 0) {
        return;
    }
    let handle = usize::try_from(set).unwrap_or(usize::MAX);
    let id = if state::object_known_shared(ObjectKind::IndirectExecutionSet, handle) {
        state::object_id_of(ObjectKind::IndirectExecutionSet, handle)
    } else {
        ObjectId::NONE
    };
    if id.is_none() {
        state::blocker_now(
            "vkUpdateIndirectExecutionSetShaderEXT updated an indirect execution set the capture never created"
                .to_owned(),
        );
        return;
    }
    let writes = if writes.is_null() {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(writes, count as usize) }
    };
    state::update_object_shared(id, |object| {
        if let Object::IndirectExecutionSet(set) = object {
            crate::layer::dgc::update_shader_writes(set, writes);
        }
    });
}

pub unsafe extern "system" fn create_micromap(
    device: vk::Device,
    create_info: *const vk::MicromapCreateInfoEXT<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    micromap: *mut vk::MicromapEXT,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(next.create_micromap, "vkCreateMicromapEXT") else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, micromap) };
    if result != vk::Result::SUCCESS || micromap.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let created = unsafe { *micromap };
    let object = Object::Micromap(translate::micromap(unsafe { &*create_info }));
    state::register_object_shared(
        device,
        ObjectKind::Micromap,
        handle_of(created),
        object,
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_micromap(
    device: vk::Device,
    micromap: vk::MicromapEXT,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(next.destroy_micromap, "vkDestroyMicromapEXT") else {
        return;
    };
    unsafe { destroy(device, micromap, allocator) };
    state::destroy_object_shared(ObjectKind::Micromap, handle_of(micromap));
}

pub unsafe extern "system" fn build_micromaps(
    device: vk::Device,
    deferred_operation: vk::DeferredOperationKHR,
    info_count: u32,
    infos: *const vk::MicromapBuildInfoEXT<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(build) = state::next_function(next.build_micromaps, "vkBuildMicromapsEXT") else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { build(device, deferred_operation, info_count, infos) };
    unsafe {
        crate::layer::hostrt::build_micromaps(
            device,
            &next,
            deferred_operation,
            result,
            info_count,
            infos,
        )
    };
    result
}

pub unsafe extern "system" fn copy_micromap(
    device: vk::Device,
    deferred_operation: vk::DeferredOperationKHR,
    info: *const vk::CopyMicromapInfoEXT<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(copy) = state::next_function(next.copy_micromap, "vkCopyMicromapEXT") else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { copy(device, deferred_operation, info) };
    unsafe { crate::layer::hostrt::copy_micromap(device, &next, deferred_operation, result, info) };
    result
}

pub unsafe extern "system" fn copy_micromap_to_memory(
    device: vk::Device,
    deferred_operation: vk::DeferredOperationKHR,
    info: *const vk::CopyMicromapToMemoryInfoEXT<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(copy) =
        state::next_function(next.copy_micromap_to_memory, "vkCopyMicromapToMemoryEXT")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { copy(device, deferred_operation, info) };
    unsafe {
        crate::layer::hostrt::copy_micromap_to_memory(
            device,
            &next,
            deferred_operation,
            result,
            info,
        )
    };
    result
}

pub unsafe extern "system" fn copy_memory_to_micromap(
    device: vk::Device,
    deferred_operation: vk::DeferredOperationKHR,
    info: *const vk::CopyMemoryToMicromapInfoEXT<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(copy) =
        state::next_function(next.copy_memory_to_micromap, "vkCopyMemoryToMicromapEXT")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { copy(device, deferred_operation, info) };
    unsafe {
        crate::layer::hostrt::copy_memory_to_micromap(
            device,
            &next,
            deferred_operation,
            result,
            info,
        )
    };
    result
}

pub unsafe extern "system" fn get_buffer_device_address(
    device: vk::Device,
    info: *const vk::BufferDeviceAddressInfo<'_>,
) -> vk::DeviceAddress {
    let Some(next) = state::device_next(device) else {
        return 0;
    };
    let Some(address_of) =
        state::next_function(next.get_buffer_device_address, "vkGetBufferDeviceAddress")
    else {
        return 0;
    };
    let address = unsafe { address_of(device, info) };
    let Some(info) = (unsafe { info.as_ref() }) else {
        return address;
    };
    if !state::tables().capturing() || info.buffer.is_null() {
        return address;
    }
    state::register_buffer_address_shared(handle_of(info.buffer), address);
    address
}

pub unsafe extern "system" fn get_image_view_handle_nvx(
    device: vk::Device,
    info: *const vk::ImageViewHandleInfoNVX<'_>,
) -> u32 {
    let Some(next) = state::device_next(device) else {
        return 0;
    };
    let Some(get) = next.get_image_view_handle_nvx else {
        return 0;
    };
    let value = unsafe { get(device, info) };
    record_image_view_handle_nvx(device, info, false, u64::from(value));
    value
}

pub unsafe extern "system" fn get_image_view_handle64_nvx(
    device: vk::Device,
    info: *const vk::ImageViewHandleInfoNVX<'_>,
) -> u64 {
    let Some(next) = state::device_next(device) else {
        return 0;
    };
    let Some(get) = next.get_image_view_handle64_nvx else {
        return 0;
    };
    let value = unsafe { get(device, info) };
    record_image_view_handle_nvx(device, info, true, value);
    value
}

fn record_image_view_handle_nvx(
    device: vk::Device,
    info: *const vk::ImageViewHandleInfoNVX<'_>,
    wide: bool,
    value: u64,
) {
    if !state::tables().capturing() {
        return;
    }
    let Some(info) = (unsafe { info.as_ref() }) else {
        return;
    };
    if !info.p_next.is_null() {
        state::warning_now(
            "a VkImageViewHandleInfoNVX carried pNext structures, which godray does not model, so it ignored them"
                .to_owned(),
        );
    }
    let view = state::object_id_of(ObjectKind::ImageView, handle_of(info.image_view));
    if view.is_none() {
        state::warning_now(
            "vkGetImageViewHandleNVX queried an image view whose creation the capture did not record"
                .to_owned(),
        );
        return;
    }
    let sampler = if info.sampler.is_null() {
        None
    } else {
        let id = state::object_id_of(ObjectKind::Sampler, handle_of(info.sampler));
        if id.is_none() {
            state::warning_now(
                "vkGetImageViewHandleNVX queried an image view with a sampler the capture did not record"
                    .to_owned(),
            );
            return;
        }
        Some(id)
    };
    if state::device_index_of_handle(device.as_raw() as usize).is_none() {
        state::warning_now(
            "vkGetImageViewHandleNVX was called on a device the capture does not know".to_owned(),
        );
        return;
    }
    let record =
        godray_model::record::Record::ImageViewHandle(godray_model::vulkan::ImageViewHandle {
            key: godray_model::vulkan::ImageViewHandleKey {
                view,
                descriptor_type: info.descriptor_type.as_raw() as u32,
                sampler,
                wide,
            },
            value,
        });
    state::tables().push_object_record_for(view, record);
}

pub unsafe extern "system" fn get_image_view_address_nvx(
    device: vk::Device,
    image_view: vk::ImageView,
    properties: *mut vk::ImageViewAddressPropertiesNVX<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = next.get_image_view_address_nvx else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { get(device, image_view, properties) };
    if result != vk::Result::SUCCESS || !state::tables().capturing() {
        return result;
    }
    let Some(properties) = (unsafe { properties.as_ref() }) else {
        return result;
    };
    if !properties.p_next.is_null() {
        state::warning_now(
            "a VkImageViewAddressPropertiesNVX carried pNext structures, which godray does not model, so it ignored them"
                .to_owned(),
        );
    }
    let view = state::object_id_of(ObjectKind::ImageView, handle_of(image_view));
    if view.is_none() {
        state::warning_now(
            "vkGetImageViewAddressNVX queried an image view whose creation the capture did not record"
                .to_owned(),
        );
        return result;
    }
    state::tables().push_object_record_for(
        view,
        godray_model::record::Record::ImageViewAddress(godray_model::vulkan::ImageViewAddress {
            view,
            address: properties.device_address,
            size: properties.size,
        }),
    );
    result
}

pub unsafe extern "system" fn get_device_combined_image_sampler_index_nvx(
    device: vk::Device,
    image_view_index: u64,
    sampler_index: u64,
) -> u64 {
    let Some(next) = state::device_next(device) else {
        return 0;
    };
    let Some(get) = next.get_device_combined_image_sampler_index_nvx else {
        return 0;
    };
    let index = unsafe { get(device, image_view_index, sampler_index) };
    if state::tables().capturing() {
        let Some(device_index) = state::device_index_of_handle(device.as_raw() as usize) else {
            state::warning_now(
                "vkGetDeviceCombinedImageSamplerIndexNVX was called on a device the capture does not know"
                    .to_owned(),
            );
            return index;
        };
        state::tables().push_meta_record(godray_model::record::Record::CombinedImageSamplerIndex(
            godray_model::vulkan::CombinedImageSamplerIndex {
                device: device_index,
                image_view_index,
                sampler_index,
                index,
            },
        ));
    }
    index
}

unsafe fn prepare_ray_tracing_pipelines(
    device: vk::Device,
    count: u32,
    create_infos: *const vk::RayTracingPipelineCreateInfoKHR<'_>,
) -> Option<Vec<Option<godray_model::vulkan::RayTracingPipeline>>> {
    if create_infos.is_null() || count == 0 {
        state::blocker_now(
            "vkCreateRayTracingPipelinesKHR returned success without pipeline create infos"
                .to_owned(),
        );
        return None;
    }
    let infos = unsafe { std::slice::from_raw_parts(create_infos, count as usize) };
    Some(
        infos
            .iter()
            .map(|info| Some(translate::ray_tracing_pipeline(info, device)))
            .collect(),
    )
}

pub(crate) unsafe fn finish_deferred_ray_tracing_pipelines(
    device: vk::Device,
    models: Vec<Option<godray_model::vulkan::RayTracingPipeline>>,
    pipelines: usize,
    count: usize,
) {
    if pipelines == 0 || count == 0 {
        return;
    }
    let created = unsafe { std::slice::from_raw_parts(pipelines as *const vk::Pipeline, count) };
    for (model, pipeline) in models.into_iter().zip(created.iter()) {
        let Some(model) = model else {
            continue;
        };
        if pipeline.is_null() {
            continue;
        }
        state::register_object_shared(
            device,
            ObjectKind::RayTracingPipeline,
            handle_of(*pipeline),
            Object::RayTracingPipeline(model),
            ResourceEntry::Other,
        );
    }
}

pub unsafe extern "system" fn create_ray_tracing_pipelines(
    device: vk::Device,
    deferred_operation: vk::DeferredOperationKHR,
    pipeline_cache: vk::PipelineCache,
    count: u32,
    create_infos: *const vk::RayTracingPipelineCreateInfoKHR<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    pipelines: *mut vk::Pipeline,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_ray_tracing_pipelines,
        "vkCreateRayTracingPipelinesKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe {
        create(
            device,
            deferred_operation,
            pipeline_cache,
            count,
            create_infos,
            allocator,
            pipelines,
        )
    };
    if !state::tables().capturing() {
        return result;
    }
    let Some(outcome) =
        deferred::check_completion(result, deferred_operation, "vkCreateRayTracingPipelinesKHR")
    else {
        return result;
    };
    if pipelines.is_null() {
        state::blocker_now(
            "vkCreateRayTracingPipelinesKHR returned success without an output pipeline array"
                .to_owned(),
        );
        return result;
    }
    let Some(models) = (unsafe { prepare_ray_tracing_pipelines(device, count, create_infos) })
    else {
        return result;
    };
    match outcome {
        SubmissionOutcome::Complete => {
            unsafe {
                finish_deferred_ray_tracing_pipelines(
                    device,
                    models,
                    pipelines as usize,
                    count as usize,
                )
            };
        }
        SubmissionOutcome::Deferred => {
            deferred::defer(
                device,
                deferred_operation,
                godray_model::vulkan::DeferredOperationKind::CreateRayTracingPipelines,
                count,
                Effect::RayTracingPipelines {
                    models,
                    pipelines: pipelines as usize,
                    count: count as usize,
                },
            );
        }
    }
    result
}

pub unsafe extern "system" fn get_ray_tracing_shader_group_handles(
    device: vk::Device,
    pipeline: vk::Pipeline,
    first_group: u32,
    group_count: u32,
    data_size: usize,
    data: *mut std::ffi::c_void,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(handles) = state::next_function(
        next.get_ray_tracing_shader_group_handles,
        "vkGetRayTracingShaderGroupHandlesKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { handles(device, pipeline, first_group, group_count, data_size, data) };
    if !state::tables().capturing()
        || result != vk::Result::SUCCESS
        || data.is_null()
        || data_size == 0
    {
        return result;
    }
    let id = state::object_id_of(ObjectKind::RayTracingPipeline, handle_of(pipeline));
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), data_size) };
    state::record_shader_group_handles_shared(id, first_group, group_count, bytes.to_vec());
    result
}

pub unsafe extern "system" fn create_ray_tracing_pipelines_nv(
    device: vk::Device,
    pipeline_cache: vk::PipelineCache,
    count: u32,
    create_infos: *const vk::RayTracingPipelineCreateInfoNV<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    pipelines: *mut vk::Pipeline,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_ray_tracing_pipelines_nv,
        "vkCreateRayTracingPipelinesNV",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe {
        create(
            device,
            pipeline_cache,
            count,
            create_infos,
            allocator,
            pipelines,
        )
    };
    if result != vk::Result::SUCCESS || pipelines.is_null() || create_infos.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let infos = unsafe { std::slice::from_raw_parts(create_infos, count as usize) };
    let created = unsafe { std::slice::from_raw_parts(pipelines, count as usize) };
    for (info, pipeline) in infos.iter().zip(created.iter()) {
        if pipeline.is_null() {
            continue;
        }
        let object = Object::RayTracingPipeline(translate::ray_tracing_pipeline_nv(info, device));
        state::register_object_shared(
            device,
            ObjectKind::RayTracingPipeline,
            handle_of(*pipeline),
            object,
            ResourceEntry::Other,
        );
    }
    result
}

pub unsafe extern "system" fn get_ray_tracing_shader_group_handles_nv(
    device: vk::Device,
    pipeline: vk::Pipeline,
    first_group: u32,
    group_count: u32,
    data_size: usize,
    data: *mut std::ffi::c_void,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(handles) = state::next_function(
        next.get_ray_tracing_shader_group_handles_nv,
        "vkGetRayTracingShaderGroupHandlesNV",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { handles(device, pipeline, first_group, group_count, data_size, data) };
    if !state::tables().capturing()
        || result != vk::Result::SUCCESS
        || data.is_null()
        || data_size == 0
    {
        return result;
    }
    let id = state::object_id_of(ObjectKind::RayTracingPipeline, handle_of(pipeline));
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), data_size) };
    state::record_shader_group_handles_shared(id, first_group, group_count, bytes.to_vec());
    result
}

pub unsafe extern "system" fn compile_deferred_nv(
    device: vk::Device,
    pipeline: vk::Pipeline,
    shader: u32,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(compile) = state::next_function(next.compile_deferred_nv, "vkCompileDeferredNV")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    unsafe { compile(device, pipeline, shader) }
}

pub unsafe extern "system" fn get_ray_tracing_capture_replay_shader_group_handles(
    device: vk::Device,
    pipeline: vk::Pipeline,
    first_group: u32,
    group_count: u32,
    data_size: usize,
    data: *mut std::ffi::c_void,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(handles) = state::next_function(
        next.get_ray_tracing_capture_replay_shader_group_handles,
        "vkGetRayTracingCaptureReplayShaderGroupHandlesKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { handles(device, pipeline, first_group, group_count, data_size, data) };
    if state::tables().capturing() {
        state::blocker_now(
            "vkGetRayTracingCaptureReplayShaderGroupHandlesKHR asks for capture replay handles, which godray cannot rebuild"
                .to_owned(),
        );
    }
    result
}

pub unsafe extern "system" fn build_acceleration_structures(
    device: vk::Device,
    deferred_operation: vk::DeferredOperationKHR,
    build_count: u32,
    build_infos: *const vk::AccelerationStructureBuildGeometryInfoKHR<'_>,
    ranges: *const *const vk::AccelerationStructureBuildRangeInfoKHR,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(build) = state::next_function(
        next.build_acceleration_structures,
        "vkBuildAccelerationStructuresKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { build(device, deferred_operation, build_count, build_infos, ranges) };
    unsafe {
        crate::layer::hostrt::build_acceleration_structures(
            device,
            &next,
            deferred_operation,
            result,
            build_count,
            build_infos,
        )
    };
    result
}

pub unsafe extern "system" fn copy_acceleration_structure(
    device: vk::Device,
    deferred_operation: vk::DeferredOperationKHR,
    info: *const vk::CopyAccelerationStructureInfoKHR<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(copy) = state::next_function(
        next.copy_acceleration_structure,
        "vkCopyAccelerationStructureKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { copy(device, deferred_operation, info) };
    unsafe {
        crate::layer::hostrt::copy_acceleration_structure(
            device,
            &next,
            deferred_operation,
            result,
            info,
        )
    };
    result
}

pub unsafe extern "system" fn copy_acceleration_structure_to_memory(
    device: vk::Device,
    deferred_operation: vk::DeferredOperationKHR,
    info: *const vk::CopyAccelerationStructureToMemoryInfoKHR<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(copy) = state::next_function(
        next.copy_acceleration_structure_to_memory,
        "vkCopyAccelerationStructureToMemoryKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { copy(device, deferred_operation, info) };
    unsafe {
        crate::layer::hostrt::copy_acceleration_structure_to_memory(
            device,
            &next,
            deferred_operation,
            result,
            info,
        )
    };
    result
}

pub unsafe extern "system" fn copy_memory_to_acceleration_structure(
    device: vk::Device,
    deferred_operation: vk::DeferredOperationKHR,
    info: *const vk::CopyMemoryToAccelerationStructureInfoKHR<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(copy) = state::next_function(
        next.copy_memory_to_acceleration_structure,
        "vkCopyMemoryToAccelerationStructureKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { copy(device, deferred_operation, info) };
    unsafe {
        crate::layer::hostrt::copy_memory_to_acceleration_structure(
            device,
            &next,
            deferred_operation,
            result,
            info,
        )
    };
    result
}

pub unsafe extern "system" fn write_acceleration_structures_properties(
    device: vk::Device,
    count: u32,
    structures: *const vk::AccelerationStructureKHR,
    query_type: vk::QueryType,
    data_size: usize,
    data: *mut std::ffi::c_void,
    stride: usize,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(write) = state::next_function(
        next.write_acceleration_structures_properties,
        "vkWriteAccelerationStructuresPropertiesKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe {
        write(
            device, count, structures, query_type, data_size, data, stride,
        )
    };
    unsafe {
        crate::layer::hostrt::write_acceleration_structures_properties(
            result, count, structures, query_type, data_size, data, stride,
        )
    };
    result
}

pub unsafe extern "system" fn write_micromaps_properties(
    device: vk::Device,
    count: u32,
    micromaps: *const vk::MicromapEXT,
    query_type: vk::QueryType,
    data_size: usize,
    data: *mut std::ffi::c_void,
    stride: usize,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(write) = state::next_function(
        next.write_micromaps_properties,
        "vkWriteMicromapsPropertiesEXT",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe {
        write(
            device, count, micromaps, query_type, data_size, data, stride,
        )
    };
    unsafe {
        crate::layer::hostrt::write_micromaps_properties(
            result, count, micromaps, query_type, data_size, data, stride,
        )
    };
    result
}

pub unsafe extern "system" fn create_optical_flow_session(
    device: vk::Device,
    create_info: *const vk::OpticalFlowSessionCreateInfoNV<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    session: *mut vk::OpticalFlowSessionNV,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_optical_flow_session,
        "vkCreateOpticalFlowSessionNV",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, session) };
    if result != vk::Result::SUCCESS || create_info.is_null() || session.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    if !info.p_next.is_null() {
        state::blocker_now(
            "vkCreateOpticalFlowSessionNV carried pNext structures, which godray does not model"
                .to_owned(),
        );
    }
    let created = unsafe { *session };
    let model = godray_model::vulkan::OpticalFlowSession {
        width: info.width,
        height: info.height,
        image_format: info.image_format.as_raw() as u32,
        flow_vector_format: info.flow_vector_format.as_raw() as u32,
        cost_format: info.cost_format.as_raw() as u32,
        output_grid_size: info.output_grid_size.as_raw(),
        hint_grid_size: info.hint_grid_size.as_raw(),
        performance_level: info.performance_level.as_raw() as u32,
        flags: info.flags.as_raw(),
    };
    let id = state::register_object_shared(
        device,
        ObjectKind::OpticalFlowSession,
        handle_of(created),
        Object::OpticalFlowSession(model),
        ResourceEntry::Other,
    );
    state::tables()
        .optical_flow_sessions
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id, [None; 9]);
    result
}

pub unsafe extern "system" fn destroy_optical_flow_session(
    device: vk::Device,
    session: vk::OpticalFlowSessionNV,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_optical_flow_session,
        "vkDestroyOpticalFlowSessionNV",
    ) else {
        return;
    };
    unsafe { destroy(device, session, allocator) };
    state::destroy_object_shared(ObjectKind::OpticalFlowSession, handle_of(session));
}

pub unsafe extern "system" fn bind_optical_flow_session_image(
    device: vk::Device,
    session: vk::OpticalFlowSessionNV,
    binding_point: vk::OpticalFlowSessionBindingPointNV,
    view: vk::ImageView,
    layout: vk::ImageLayout,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(bind) = state::next_function(
        next.bind_optical_flow_session_image,
        "vkBindOpticalFlowSessionImageNV",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { bind(device, session, binding_point, view, layout) };
    if result != vk::Result::SUCCESS || !state::tables().capturing() {
        return result;
    }
    let session_id = state::object_id_of(ObjectKind::OpticalFlowSession, handle_of(session));
    let view_id = if view.is_null() {
        ObjectId::NONE
    } else {
        state::object_id_of(ObjectKind::ImageView, handle_of(view))
    };
    if session_id.is_none() {
        state::warning_now(
            "vkBindOpticalFlowSessionImageNV bound a session whose creation the capture did not record"
                .to_owned(),
        );
        return result;
    }
    let binding = binding_point.as_raw() as u32;
    state::set_optical_flow_binding(session_id, binding, view_id, layout.as_raw() as u32);
    if !view_id.is_none()
        && let Some(image) = crate::layer::emit::image_of_view_shared(view_id)
    {
        state::note_optical_flow_resource(image);
    }
    state::layer().record_host_wait(godray_model::vulkan::HostEventKind::OpticalFlowBind {
        session: session_id,
        binding,
        view: view_id,
        layout: layout.as_raw() as u32,
    });
    result
}

pub unsafe extern "system" fn optical_flow_execute(
    command_buffer: vk::CommandBuffer,
    session: vk::OpticalFlowSessionNV,
    execute_info: *const vk::OpticalFlowExecuteInfoNV<'_>,
) {
    state::with_command_buffer(
        command_buffer,
        |next, entry| {
            let Some(execute) =
                state::next_function(next.cmd_optical_flow_execute, "vkCmdOpticalFlowExecuteNV")
            else {
                crate::layer::coverage::abort_unresolved("vkCmdOpticalFlowExecuteNV");
            };
            unsafe { execute(command_buffer, session, execute_info) };
            if !state::tables().capturing() || execute_info.is_null() {
                return;
            }
            let info = unsafe { &*execute_info };
            if !info.p_next.is_null() {
                state::blocker_now(
                    "vkCmdOpticalFlowExecuteNV carried pNext structures, which godray does not model"
                        .to_owned(),
                );
            }
            let session_id =
                state::object_id_of(ObjectKind::OpticalFlowSession, handle_of(session));
            if session_id.is_none() {
                state::warning_now(
                    "vkCmdOpticalFlowExecuteNV referenced a session whose creation the capture did not record"
                        .to_owned(),
                );
            }
            let regions = if info.region_count == 0 {
                Vec::new()
            } else if info.p_regions.is_null() {
                state::blocker_now(
                    "vkCmdOpticalFlowExecuteNV declared regions with a null region pointer"
                        .to_owned(),
                );
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(info.p_regions, info.region_count as usize) }
                    .iter()
                    .map(|region| godray_model::vulkan::Rect {
                        offset: [region.offset.x, region.offset.y],
                        extent: [region.extent.width, region.extent.height],
                    })
                    .collect()
            };
            crate::layer::emit::optical_flow::execute(
                entry,
                session_id,
                info.flags.as_raw(),
                regions,
            );
        },
        || {},
    );
}

const CU_MODULE_TEXTURING_MODE_CREATE_INFO_NVX: i32 = 1_000_029_004;

#[repr(C)]
struct CuModuleTexturingModeCreateInfoNvx {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    use64bit_texturing: vk::Bool32,
}

fn c_string(pointer: *const std::ffi::c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    unsafe { std::ffi::CStr::from_ptr(pointer) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

pub unsafe extern "system" fn create_tensor(
    device: vk::Device,
    create_info: *const godray_model::vulkan::tensor::TensorCreateInfoArm,
    allocator: *const vk::AllocationCallbacks<'_>,
    tensor: *mut u64,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(next.create_tensor_arm, "vkCreateTensorARM") else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, tensor) };
    if result != vk::Result::SUCCESS || create_info.is_null() || tensor.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    if info.p_description.is_null() {
        state::blocker_now(
            "vkCreateTensorARM named no tensor description, so replay cannot recreate the tensor"
                .to_owned(),
        );
        return result;
    }
    let description = unsafe {
        &*info
            .p_description
            .cast::<godray_model::vulkan::tensor::TensorDescriptionArm>()
    };
    if description.dimension_count == 0
        || description.dimension_count as usize
            > godray_model::vulkan::object::MAX_TENSOR_DIMENSIONS
        || description.p_dimensions.is_null()
    {
        state::blocker_now(
            "vkCreateTensorARM described a tensor whose dimensions godray cannot capture"
                .to_owned(),
        );
        return result;
    }
    let count = description.dimension_count as usize;
    let dimensions =
        unsafe { std::slice::from_raw_parts(description.p_dimensions, count) }.to_vec();
    let strides = if description.p_strides.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(description.p_strides, count) }.to_vec()
    };
    let mut external_handle_types = 0u32;
    let mut rolling_backing = None;
    if !info.p_next.is_null() {
        let mut known = true;
        unsafe {
            crate::layer::ffi::chain_each(info.p_next, |structure_type| {
                if structure_type
                    == godray_model::vulkan::tensor::STRUCTURE_TYPE_EXTERNAL_MEMORY_TENSOR_CREATE_INFO_ARM
                {
                    if let Some(external) = crate::layer::ffi::chain_find::<
                        godray_model::vulkan::tensor::ExternalMemoryTensorCreateInfoArm,
                    >(info.p_next, structure_type)
                    {
                        external_handle_types = (*external).handle_types;
                    }
                } else if structure_type
                    == godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_ROLLING_BACKING_CREATE_INFO_ARM
                {
                    if let Some(rolling) = crate::layer::ffi::chain_find::<
                        godray_model::vulkan::tensor::TensorRollingBackingCreateInfoArm,
                    >(info.p_next, structure_type)
                    {
                        rolling_backing = Some((*rolling).wraps);
                    }
                } else {
                    known = false;
                }
            })
        }
        if !known {
            state::warning_now(
                "vkCreateTensorARM carried pNext structures godray does not model, so their state is not replayed"
                    .to_owned(),
            );
        }
    }
    let queue_families =
        if info.queue_family_index_count == 0 || info.p_queue_family_indices.is_null() {
            Vec::new()
        } else {
            unsafe {
                std::slice::from_raw_parts(
                    info.p_queue_family_indices,
                    info.queue_family_index_count as usize,
                )
            }
            .to_vec()
        };
    let model = godray_model::vulkan::Tensor {
        flags: info.flags,
        tiling: description.tiling as u32,
        format: description.format as u32,
        dimensions,
        strides,
        usage: description.usage,
        sharing_mode: info.sharing_mode as u32,
        queue_families,
        external_handle_types,
        rolling_backing,
        memory: godray_model::vulkan::MemoryBinding::default(),
    };
    state::register_object_shared(
        device,
        ObjectKind::Tensor,
        unsafe { *tensor } as usize,
        Object::Tensor(model),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_tensor(
    device: vk::Device,
    tensor: u64,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(next.destroy_tensor_arm, "vkDestroyTensorARM") else {
        return;
    };
    unsafe { destroy(device, tensor, allocator) };
    state::destroy_object_shared(ObjectKind::Tensor, tensor as usize);
}

pub unsafe extern "system" fn create_tensor_view(
    device: vk::Device,
    create_info: *const godray_model::vulkan::tensor::TensorViewCreateInfoArm,
    allocator: *const vk::AllocationCallbacks<'_>,
    view: *mut u64,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(next.create_tensor_view_arm, "vkCreateTensorViewARM")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, view) };
    if result != vk::Result::SUCCESS || create_info.is_null() || view.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    if !info.p_next.is_null() {
        state::warning_now(
            "vkCreateTensorViewARM carried pNext structures godray does not model, so their state is not replayed"
                .to_owned(),
        );
    }
    let tensor = state::object_id_of(ObjectKind::Tensor, info.tensor as usize);
    let model = godray_model::vulkan::TensorView {
        tensor,
        format: info.format as u32,
        flags: info.flags,
    };
    state::register_object_shared(
        device,
        ObjectKind::TensorView,
        unsafe { *view } as usize,
        Object::TensorView(model),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_tensor_view(
    device: vk::Device,
    view: u64,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) =
        state::next_function(next.destroy_tensor_view_arm, "vkDestroyTensorViewARM")
    else {
        return;
    };
    unsafe { destroy(device, view, allocator) };
    state::destroy_object_shared(ObjectKind::TensorView, view as usize);
}

pub unsafe extern "system" fn bind_tensor_memory(
    device: vk::Device,
    bind_info_count: u32,
    bind_infos: *const godray_model::vulkan::tensor::BindTensorMemoryInfoArm,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(bind) = state::next_function(next.bind_tensor_memory_arm, "vkBindTensorMemoryARM")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { bind(device, bind_info_count, bind_infos) };
    if result != vk::Result::SUCCESS
        || bind_infos.is_null()
        || bind_info_count == 0
        || !state::tables().capturing()
    {
        return result;
    }
    let infos = unsafe { std::slice::from_raw_parts(bind_infos, bind_info_count as usize) };
    for info in infos {
        if !info.p_next.is_null() {
            state::warning_now(
                "vkBindTensorMemoryARM carried pNext structures godray does not model".to_owned(),
            );
        }
        let tensor = state::object_id_of(ObjectKind::Tensor, info.tensor as usize);
        let memory = state::object_id_of(ObjectKind::Memory, info.memory as usize);
        let size = if let Some(query) = next.get_tensor_memory_requirements_arm {
            let mut requirements = vk::MemoryRequirements2::default();
            let request = godray_model::vulkan::tensor::TensorMemoryRequirementsInfoArm {
                s_type:
                    godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_MEMORY_REQUIREMENTS_INFO_ARM,
                p_next: std::ptr::null(),
                tensor: info.tensor,
            };
            unsafe { query(device, &request, &mut requirements) };
            requirements.memory_requirements.size
        } else {
            0
        };
        state::bind_memory_shared(tensor, memory, info.memory_offset, size);
    }
    result
}

pub unsafe extern "system" fn create_cuda_module(
    device: vk::Device,
    create_info: *const vk::CudaModuleCreateInfoNV<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    module: *mut vk::CudaModuleNV,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(next.create_cuda_module, "vkCreateCudaModuleNV") else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, module) };
    if result != vk::Result::SUCCESS || module.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    if !info.p_next.is_null() {
        state::blocker_now(
            "vkCreateCudaModuleNV carried pNext structures, which godray does not model".to_owned(),
        );
    }
    if info.data_size == 0 || info.p_data.is_null() {
        state::blocker_now(
            "vkCreateCudaModuleNV created a module without module code, so replay cannot recreate it"
                .to_owned(),
        );
        return result;
    }
    let code =
        unsafe { std::slice::from_raw_parts(info.p_data.cast::<u8>(), info.data_size).to_vec() };
    state::register_object_shared(
        device,
        ObjectKind::CudaModule,
        handle_of(unsafe { *module }),
        Object::CudaModule(godray_model::vulkan::CudaModule { code }),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_cuda_module(
    device: vk::Device,
    module: vk::CudaModuleNV,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(next.destroy_cuda_module, "vkDestroyCudaModuleNV")
    else {
        return;
    };
    unsafe { destroy(device, module, allocator) };
    state::destroy_object_shared(ObjectKind::CudaModule, handle_of(module));
}

pub unsafe extern "system" fn create_cuda_function(
    device: vk::Device,
    create_info: *const vk::CudaFunctionCreateInfoNV<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    function: *mut vk::CudaFunctionNV,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(next.create_cuda_function, "vkCreateCudaFunctionNV")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, function) };
    if result != vk::Result::SUCCESS || function.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    if !info.p_next.is_null() {
        state::blocker_now(
            "vkCreateCudaFunctionNV carried pNext structures, which godray does not model"
                .to_owned(),
        );
    }
    let Some(name) = c_string(info.p_name) else {
        state::blocker_now(
            "vkCreateCudaFunctionNV named a function with an invalid entry point string".to_owned(),
        );
        return result;
    };
    let module = state::object_id_of(ObjectKind::CudaModule, handle_of(info.module));
    if module.is_none() {
        state::blocker_now(
            "vkCreateCudaFunctionNV referenced a module whose creation the capture did not record"
                .to_owned(),
        );
    }
    state::register_object_shared(
        device,
        ObjectKind::CudaFunction,
        handle_of(unsafe { *function }),
        Object::CudaFunction(godray_model::vulkan::CudaFunction { module, name }),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_cuda_function(
    device: vk::Device,
    function: vk::CudaFunctionNV,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(next.destroy_cuda_function, "vkDestroyCudaFunctionNV")
    else {
        return;
    };
    unsafe { destroy(device, function, allocator) };
    state::destroy_object_shared(ObjectKind::CudaFunction, handle_of(function));
}

pub unsafe extern "system" fn create_cu_module_nvx(
    device: vk::Device,
    create_info: *const vk::CuModuleCreateInfoNVX<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    module: *mut vk::CuModuleNVX,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(next.create_cu_module_nvx, "vkCreateCuModuleNVX")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, module) };
    if result != vk::Result::SUCCESS || module.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    let mut use64bit_texturing = None;
    if !info.p_next.is_null() {
        let pointer = unsafe {
            crate::layer::ffi::chain_find::<CuModuleTexturingModeCreateInfoNvx>(
                info.p_next,
                CU_MODULE_TEXTURING_MODE_CREATE_INFO_NVX,
            )
        };
        if let Some(pointer) = pointer {
            let raw = unsafe { &*pointer };
            if !raw.p_next.is_null() {
                state::blocker_now(
                    "vkCreateCuModuleNVX carried pNext structures beyond texturing mode, which godray does not model"
                        .to_owned(),
                );
            }
            use64bit_texturing = Some(raw.use64bit_texturing != 0);
        } else {
            state::blocker_now(
                "vkCreateCuModuleNVX carried pNext structures, which godray does not model"
                    .to_owned(),
            );
        }
    }
    if info.data_size == 0 || info.p_data.is_null() {
        state::blocker_now(
            "vkCreateCuModuleNVX created a module without module code, so replay cannot recreate it"
                .to_owned(),
        );
        return result;
    }
    let code =
        unsafe { std::slice::from_raw_parts(info.p_data.cast::<u8>(), info.data_size).to_vec() };
    state::register_object_shared(
        device,
        ObjectKind::CuModule,
        handle_of(unsafe { *module }),
        Object::CuModule(godray_model::vulkan::CuModule {
            code,
            use64bit_texturing,
        }),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_cu_module_nvx(
    device: vk::Device,
    module: vk::CuModuleNVX,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(next.destroy_cu_module_nvx, "vkDestroyCuModuleNVX")
    else {
        return;
    };
    unsafe { destroy(device, module, allocator) };
    state::destroy_object_shared(ObjectKind::CuModule, handle_of(module));
}

pub unsafe extern "system" fn create_cu_function_nvx(
    device: vk::Device,
    create_info: *const vk::CuFunctionCreateInfoNVX<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    function: *mut vk::CuFunctionNVX,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(next.create_cu_function_nvx, "vkCreateCuFunctionNVX")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, function) };
    if result != vk::Result::SUCCESS || function.is_null() || create_info.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    if !info.p_next.is_null() {
        state::blocker_now(
            "vkCreateCuFunctionNVX carried pNext structures, which godray does not model"
                .to_owned(),
        );
    }
    let Some(name) = c_string(info.p_name) else {
        state::blocker_now(
            "vkCreateCuFunctionNVX named a function with an invalid entry point string".to_owned(),
        );
        return result;
    };
    let module = state::object_id_of(ObjectKind::CuModule, handle_of(info.module));
    if module.is_none() {
        state::blocker_now(
            "vkCreateCuFunctionNVX referenced a module whose creation the capture did not record"
                .to_owned(),
        );
    }
    state::register_object_shared(
        device,
        ObjectKind::CuFunction,
        handle_of(unsafe { *function }),
        Object::CuFunction(godray_model::vulkan::CuFunction { module, name }),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_cu_function_nvx(
    device: vk::Device,
    function: vk::CuFunctionNVX,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) =
        state::next_function(next.destroy_cu_function_nvx, "vkDestroyCuFunctionNVX")
    else {
        return;
    };
    unsafe { destroy(device, function, allocator) };
    state::destroy_object_shared(ObjectKind::CuFunction, handle_of(function));
}

type PreparedDataGraphPipelines = (
    Vec<Option<godray_model::vulkan::DataGraphPipeline>>,
    Vec<Option<Vec<u8>>>,
);

unsafe fn prepare_data_graph_pipelines(
    count: u32,
    create_infos: *const godray_model::vulkan::data_graph::DataGraphPipelineCreateInfoArm,
) -> Option<PreparedDataGraphPipelines> {
    if create_infos.is_null() || count == 0 {
        state::blocker_now(
            "vkCreateDataGraphPipelinesARM returned success without pipeline create infos"
                .to_owned(),
        );
        return None;
    }
    let infos = unsafe { std::slice::from_raw_parts(create_infos, count as usize) };
    let mut models = Vec::with_capacity(infos.len());
    let mut creation_identifiers = Vec::with_capacity(infos.len());
    for info in infos {
        match unsafe { crate::layer::data_graph::translate_pipeline(info) } {
            Ok(mut model) => {
                let creation_identifier = match &model.source {
                    godray_model::vulkan::DataGraphPipelineSource::Identifier(identifier) => {
                        Some(identifier.clone())
                    }
                    _ => None,
                };
                if let Some(identifier) = creation_identifier.as_deref() {
                    let Some((source, resources)) =
                        state::data_graph_pipeline_with_identifier(identifier)
                    else {
                        state::blocker_now(
                            "vkCreateDataGraphPipelinesARM recreated a data graph pipeline from an identifier that no captured pipeline was created with, so replay cannot rebuild it without the original pipeline cache"
                                .to_owned(),
                        );
                        models.push(None);
                        creation_identifiers.push(None);
                        continue;
                    };
                    model.source = source;
                    model.resources = resources;
                }
                models.push(Some(model));
                creation_identifiers.push(creation_identifier);
            }
            Err(message) => {
                state::blocker_now(message);
                models.push(None);
                creation_identifiers.push(None);
            }
        }
    }
    Some((models, creation_identifiers))
}

pub(crate) unsafe fn finish_deferred_data_graph_pipelines(
    device: vk::Device,
    next: &crate::layer::ffi::DeviceNext,
    models: Vec<Option<godray_model::vulkan::DataGraphPipeline>>,
    creation_identifiers: Vec<Option<Vec<u8>>>,
    pipelines: usize,
    count: usize,
) {
    if pipelines == 0 || count == 0 {
        return;
    }
    let created = unsafe { std::slice::from_raw_parts(pipelines as *const vk::Pipeline, count) };
    for ((model, creation_identifier), pipeline) in models
        .into_iter()
        .zip(creation_identifiers)
        .zip(created.iter())
    {
        let Some(mut model) = model else {
            continue;
        };
        if pipeline.as_raw() == 0 {
            continue;
        }
        if let Some(identifier) = unsafe { data_graph_identifier(next, device, *pipeline) } {
            model.identifier = Some(identifier);
        }
        if let Some(identifier) = model.identifier.as_deref() {
            state::remember_data_graph_identifier(identifier, &model.source, &model.resources);
        }
        if let Some(identifier) = creation_identifier.as_deref() {
            state::remember_data_graph_identifier(identifier, &model.source, &model.resources);
        }
        state::register_object_shared(
            device,
            ObjectKind::DataGraphPipeline,
            handle_of(*pipeline),
            Object::DataGraphPipeline(Box::new(model)),
            ResourceEntry::Other,
        );
    }
}

pub unsafe extern "system" fn create_data_graph_pipelines(
    device: vk::Device,
    deferred_operation: vk::DeferredOperationKHR,
    pipeline_cache: vk::PipelineCache,
    create_info_count: u32,
    create_infos: *const godray_model::vulkan::data_graph::DataGraphPipelineCreateInfoArm,
    allocator: *const vk::AllocationCallbacks<'_>,
    pipelines: *mut vk::Pipeline,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_data_graph_pipelines_arm,
        "vkCreateDataGraphPipelinesARM",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe {
        create(
            device,
            deferred_operation,
            pipeline_cache,
            create_info_count,
            create_infos,
            allocator,
            pipelines,
        )
    };
    if !state::tables().capturing() {
        return result;
    }
    let Some(outcome) =
        deferred::check_completion(result, deferred_operation, "vkCreateDataGraphPipelinesARM")
    else {
        return result;
    };
    if pipelines.is_null() {
        state::blocker_now(
            "vkCreateDataGraphPipelinesARM returned success without an output pipeline array"
                .to_owned(),
        );
        return result;
    }
    let Some((models, creation_identifiers)) =
        (unsafe { prepare_data_graph_pipelines(create_info_count, create_infos) })
    else {
        return result;
    };
    match outcome {
        SubmissionOutcome::Complete => {
            unsafe {
                finish_deferred_data_graph_pipelines(
                    device,
                    &next,
                    models,
                    creation_identifiers,
                    pipelines as usize,
                    create_info_count as usize,
                )
            };
        }
        SubmissionOutcome::Deferred => {
            deferred::defer(
                device,
                deferred_operation,
                godray_model::vulkan::DeferredOperationKind::CreateDataGraphPipelines,
                create_info_count,
                Effect::DataGraphPipelines {
                    models,
                    creation_identifiers,
                    pipelines: pipelines as usize,
                    count: create_info_count as usize,
                },
            );
        }
    }
    result
}

unsafe fn data_graph_identifier(
    next: &crate::layer::ffi::DeviceNext,
    device: vk::Device,
    pipeline: vk::Pipeline,
) -> Option<Vec<u8>> {
    let query = next.get_data_graph_pipeline_properties_arm?;
    let info = godray_model::vulkan::data_graph::DataGraphPipelineInfoArm {
        s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_INFO_ARM,
        p_next: std::ptr::null(),
        data_graph_pipeline: pipeline.as_raw(),
    };
    let mut result =
        godray_model::vulkan::data_graph::DataGraphPipelinePropertyQueryResultArm {
            s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_PROPERTY_QUERY_RESULT_ARM,
            p_next: std::ptr::null_mut(),
            property: godray_model::vulkan::data_graph::DATA_GRAPH_PIPELINE_PROPERTY_IDENTIFIER_ARM,
            is_text: 0,
            data_size: 0,
            p_data: std::ptr::null_mut(),
        };
    let status = unsafe { query(device, &info, 1, &mut result) };
    if status != vk::Result::SUCCESS || result.data_size == 0 {
        return None;
    }
    let mut bytes = vec![0u8; result.data_size];
    result.p_data = bytes.as_mut_ptr().cast();
    result.data_size = bytes.len();
    let status = unsafe { query(device, &info, 1, &mut result) };
    if status == vk::Result::SUCCESS {
        bytes.truncate(result.data_size.min(bytes.len()));
        Some(bytes)
    } else if status == vk::Result::INCOMPLETE
        && result.data_size > 0
        && result.data_size <= bytes.len()
    {
        bytes.truncate(result.data_size);
        Some(bytes)
    } else {
        None
    }
}

pub unsafe extern "system" fn create_data_graph_pipeline_session(
    device: vk::Device,
    create_info: *const godray_model::vulkan::data_graph::DataGraphPipelineSessionCreateInfoArm,
    allocator: *const vk::AllocationCallbacks<'_>,
    session: *mut u64,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_data_graph_pipeline_session_arm,
        "vkCreateDataGraphPipelineSessionARM",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, session) };
    if result != vk::Result::SUCCESS
        || create_info.is_null()
        || session.is_null()
        || !state::tables().capturing()
    {
        return result;
    }
    let info = unsafe { &*create_info };
    match unsafe { crate::layer::data_graph::session_created(info) } {
        Ok((flags, pipeline, neural_statistics)) => {
            state::register_object_shared(
                device,
                ObjectKind::DataGraphPipelineSession,
                unsafe { *session } as usize,
                Object::DataGraphPipelineSession(godray_model::vulkan::DataGraphPipelineSession {
                    flags,
                    pipeline,
                    bindings: Vec::new(),
                    neural_statistics,
                }),
                ResourceEntry::Other,
            );
        }
        Err(message) => state::blocker_now(message),
    }
    result
}

pub unsafe extern "system" fn destroy_data_graph_pipeline_session(
    device: vk::Device,
    session: u64,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_data_graph_pipeline_session_arm,
        "vkDestroyDataGraphPipelineSessionARM",
    ) else {
        return;
    };
    unsafe { destroy(device, session, allocator) };
    state::destroy_object_shared(ObjectKind::DataGraphPipelineSession, session as usize);
}

pub unsafe extern "system" fn bind_data_graph_pipeline_session_memory(
    device: vk::Device,
    bind_info_count: u32,
    bind_infos: *const godray_model::vulkan::data_graph::BindDataGraphPipelineSessionMemoryInfoArm,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(bind) = state::next_function(
        next.bind_data_graph_pipeline_session_memory_arm,
        "vkBindDataGraphPipelineSessionMemoryARM",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { bind(device, bind_info_count, bind_infos) };
    if result != vk::Result::SUCCESS
        || bind_infos.is_null()
        || bind_info_count == 0
        || !state::tables().capturing()
    {
        return result;
    }
    let infos = unsafe { std::slice::from_raw_parts(bind_infos, bind_info_count as usize) };
    let mut updates = Vec::new();
    for info in infos {
        if info.s_type
            != godray_model::vulkan::data_graph::STRUCTURE_TYPE_BIND_DATA_GRAPH_PIPELINE_SESSION_MEMORY_INFO_ARM
        {
            state::blocker_now(format!(
                "vkBindDataGraphPipelineSessionMemoryARM carried structure type {}",
                info.s_type
            ));
            continue;
        }
        if !info.p_next.is_null() {
            state::blocker_now(
                "vkBindDataGraphPipelineSessionMemoryARM carried pNext structures, which godray does not model"
                    .to_owned(),
            );
            continue;
        }
        let session =
            state::object_id_of(ObjectKind::DataGraphPipelineSession, info.session as usize);
        if session.is_none() {
            state::blocker_now(
                "vkBindDataGraphPipelineSessionMemoryARM named a session the capture does not hold"
                    .to_owned(),
            );
            continue;
        }
        let memory = state::object_id_of(ObjectKind::Memory, info.memory as usize);
        if memory.is_none() {
            state::blocker_now(
                "vkBindDataGraphPipelineSessionMemoryARM named memory the capture does not hold"
                    .to_owned(),
            );
            continue;
        }
        let Some(query) = next.get_data_graph_pipeline_session_memory_requirements_arm else {
            state::blocker_now(
                "vkGetDataGraphPipelineSessionMemoryRequirementsARM is unavailable, so godray cannot determine a data graph session binding size"
                    .to_owned(),
            );
            continue;
        };
        let request = godray_model::vulkan::data_graph::DataGraphPipelineSessionMemoryRequirementsInfoArm {
            s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_SESSION_MEMORY_REQUIREMENTS_INFO_ARM,
            p_next: std::ptr::null(),
            session: info.session,
            bind_point: info.bind_point,
            object_index: info.object_index,
        };
        let mut requirements = vk::MemoryRequirements2::default();
        unsafe { query(device, &request, &mut requirements) };
        updates.push((
            session,
            godray_model::vulkan::DataGraphSessionBinding {
                bind_point: info.bind_point,
                object_index: info.object_index,
                memory,
                offset: info.memory_offset,
                size: requirements.memory_requirements.size,
            },
        ));
    }
    for (session, binding) in updates {
        state::update_object_shared(session, |object| {
            if let Object::DataGraphPipelineSession(session) = object {
                session.bind(binding);
            }
        });
    }
    result
}

pub unsafe extern "system" fn create_video_session(
    device: vk::Device,
    create_info: *const vk::VideoSessionCreateInfoKHR<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    session: *mut vk::VideoSessionKHR,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) =
        state::next_function(next.create_video_session_khr, "vkCreateVideoSessionKHR")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, session) };
    if result != vk::Result::SUCCESS || create_info.is_null() || session.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let Some(info) = (unsafe { create_info.as_ref() }) else {
        return result;
    };
    let Some(model) = (unsafe { crate::layer::video::capture_session(info) }) else {
        return result;
    };
    let created = unsafe { *session };
    state::register_object_shared(
        device,
        ObjectKind::VideoSession,
        handle_of(created),
        Object::VideoSession(model),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_video_session(
    device: vk::Device,
    session: vk::VideoSessionKHR,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) =
        state::next_function(next.destroy_video_session_khr, "vkDestroyVideoSessionKHR")
    else {
        return;
    };
    unsafe { destroy(device, session, allocator) };
    state::destroy_object_shared(ObjectKind::VideoSession, handle_of(session));
}

pub unsafe extern "system" fn create_video_session_parameters(
    device: vk::Device,
    create_info: *const vk::VideoSessionParametersCreateInfoKHR<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    parameters: *mut vk::VideoSessionParametersKHR,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_video_session_parameters_khr,
        "vkCreateVideoSessionParametersKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, parameters) };
    if result != vk::Result::SUCCESS || create_info.is_null() || parameters.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let Some(info) = (unsafe { create_info.as_ref() }) else {
        return result;
    };
    let Some(model) = (unsafe { crate::layer::video::capture_session_parameters(info) }) else {
        return result;
    };
    let created = unsafe { *parameters };
    state::register_object_shared(
        device,
        ObjectKind::VideoSessionParameters,
        handle_of(created),
        Object::VideoSessionParameters(Box::new(model)),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn update_video_session_parameters(
    device: vk::Device,
    parameters: vk::VideoSessionParametersKHR,
    update_info: *const vk::VideoSessionParametersUpdateInfoKHR<'_>,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(update) = state::next_function(
        next.update_video_session_parameters_khr,
        "vkUpdateVideoSessionParametersKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { update(device, parameters, update_info) };
    if result != vk::Result::SUCCESS || !state::tables().capturing() {
        return result;
    }
    let Some(info) = (unsafe { update_info.as_ref() }) else {
        return result;
    };
    let Some(captured) = (unsafe { crate::layer::video::capture_session_parameters_update(info) })
    else {
        return result;
    };
    let id = crate::layer::video::session_parameters_id(parameters);
    if id.is_none() {
        state::warning_now(
            "vkUpdateVideoSessionParametersKHR updated parameters whose creation the capture did not record"
                .to_owned(),
        );
        return result;
    }
    state::layer().record_host_wait(
        godray_model::vulkan::HostEventKind::VideoSessionParametersUpdate {
            parameters: id,
            update: Box::new(captured),
        },
    );
    result
}

pub unsafe extern "system" fn destroy_video_session_parameters(
    device: vk::Device,
    parameters: vk::VideoSessionParametersKHR,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_video_session_parameters_khr,
        "vkDestroyVideoSessionParametersKHR",
    ) else {
        return;
    };
    unsafe { destroy(device, parameters, allocator) };
    state::destroy_object_shared(ObjectKind::VideoSessionParameters, handle_of(parameters));
}

#[cfg(test)]
mod tests {
    use super::*;
    use godray_model::vulkan::extended_flags::{
        IMAGE_CREATE_FLAGS_2_CREATE_INFO_KHR, IMAGE_USAGE_FLAGS_2_CREATE_INFO_KHR,
        IMAGE_VIEW_USAGE_2_CREATE_INFO_KHR, ImageCreateFlags2CreateInfoKhr,
        ImageUsageFlags2CreateInfoKhr, ImageViewUsage2CreateInfoKhr,
    };

    #[test]
    fn extended_flag_chains_patch_and_translate_image_metadata() {
        let usage2 = ImageUsageFlags2CreateInfoKhr {
            s_type: IMAGE_USAGE_FLAGS_2_CREATE_INFO_KHR,
            p_next: std::ptr::null(),
            usage: 0x1_0000_0005,
        };
        let flags2 = ImageCreateFlags2CreateInfoKhr {
            s_type: IMAGE_CREATE_FLAGS_2_CREATE_INFO_KHR,
            p_next: (&raw const usage2).cast(),
            flags: 0x1_0000_0008,
        };
        let mut info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D {
                width: 4,
                height: 4,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL);
        info.p_next = (&raw const flags2).cast();
        let parsed = translate::image(&info);
        assert_eq!(parsed.usage, 0x1_0000_0005);
        assert!(parsed.usage_flags2);
        assert_eq!(parsed.flags, 0x1_0000_0008);
        assert!(parsed.create_flags2);

        let chain = ImageCreateChain::clone_and_patch(info.p_next, Some(7), Some(9)).unwrap();
        info.p_next = chain.head();
        let patched = translate::image(&info);
        assert_eq!(patched.usage, 7);
        assert_eq!(patched.flags, 9);

        let view_usage = ImageViewUsage2CreateInfoKhr {
            s_type: IMAGE_VIEW_USAGE_2_CREATE_INFO_KHR,
            p_next: std::ptr::null(),
            usage: 0x1_0000_0006,
        };
        let view = vk::ImageViewCreateInfo {
            p_next: (&raw const view_usage).cast(),
            ..Default::default()
        };
        let view = translate::image_view(&view);
        assert_eq!(view.usage, Some(0x1_0000_0006));
        assert!(view.usage_flags2);
    }
}
