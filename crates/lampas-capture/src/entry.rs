use std::ffi::{CStr, c_char, c_void};

use ash::vk::{self, Handle};
use lampas_model::Record;
use lampas_model::vulkan::{CaptureInfo, DeviceInfo, InstanceInfo};

use crate::ffi::{
    LAYER_NEGOTIATE_INTERFACE_STRUCT, LOADER_LAYER_INTERFACE_VERSION, NegotiateLayerInterface,
    advance_device_link, advance_instance_link, find_device_link, find_instance_link,
    instance_function,
};
use crate::state::{self, DeviceData};

pub fn initialize() {
    crate::abi::verify();
    crate::clock::calibrate();
    crate::finalize::register_exit();
    drop(state::layer());
}

fn as_entry(pointer: *const ()) -> vk::PFN_vkVoidFunction {
    Some(unsafe { std::mem::transmute::<*const (), unsafe extern "system" fn()>(pointer) })
}

#[unsafe(export_name = "vkNegotiateLoaderLayerInterfaceVersion")]
pub unsafe extern "system" fn negotiate_loader_layer_interface_version(
    negotiate: *mut NegotiateLayerInterface,
) -> vk::Result {
    if negotiate.is_null() {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    }
    initialize();
    let interface = unsafe { &mut *negotiate };
    if interface.s_type != LAYER_NEGOTIATE_INTERFACE_STRUCT {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    }
    interface.loader_layer_interface_version = LOADER_LAYER_INTERFACE_VERSION;
    interface.get_instance_proc_addr = Some(get_instance_proc_addr);
    interface.get_device_proc_addr = Some(get_device_proc_addr);
    interface.get_physical_device_proc_addr = Some(layer_get_physical_device_proc_addr);
    vk::Result::SUCCESS
}

unsafe extern "system" fn layer_get_physical_device_proc_addr(
    instance: vk::Instance,
    name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    if instance.is_null() || name.is_null() {
        return None;
    }
    let function = unsafe { CStr::from_ptr(name) };
    if function.to_bytes() == b"vkEnumeratePhysicalDeviceShaderInstrumentationMetricsARM" {
        return as_entry(
            crate::instrumentation::enumerate_physical_device_shader_instrumentation_metrics_arm
                as *const (),
        );
    }
    let next = state::instance_next(instance)?;
    if let Some(entry) = instance_entry(name) {
        return Some(entry);
    }
    let next_physical_device = next.get_physical_device_proc_addr?;
    unsafe { next_physical_device(instance, name) }
}

#[unsafe(export_name = "vkGetInstanceProcAddr")]
pub unsafe extern "system" fn get_instance_proc_addr(
    instance: vk::Instance,
    name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    if name.is_null() {
        return None;
    }
    initialize();
    if let Some(entry) = pre_instance_entry(name) {
        return Some(entry);
    }
    if instance.as_raw() == 0 {
        return None;
    }
    let next = state::instance_next(instance)?;
    let next_pointer = unsafe { (next.get_instance_proc_addr)(instance, name) };
    next_pointer?;
    instance_entry(name)
        .or_else(|| crate::dispatch::device_entry(name))
        .or(next_pointer)
}

fn pre_instance_entry(name: *const c_char) -> vk::PFN_vkVoidFunction {
    let name = unsafe { CStr::from_ptr(name) };
    match name.to_bytes() {
        b"vkCreateInstance" => as_entry(create_instance as *const ()),
        b"vkEnumerateInstanceExtensionProperties" => {
            as_entry(enumerate_instance_extension_properties as *const ())
        }
        b"vkGetInstanceProcAddr" => as_entry(get_instance_proc_addr as *const ()),
        _ => None,
    }
}

fn instance_entry(name: *const c_char) -> vk::PFN_vkVoidFunction {
    let name = unsafe { CStr::from_ptr(name) };
    match name.to_bytes() {
        b"vkDestroyInstance" => as_entry(destroy_instance as *const ()),
        b"vkEnumeratePhysicalDevices" => as_entry(enumerate_physical_devices as *const ()),
        b"vkGetPhysicalDeviceProperties" => as_entry(get_physical_device_properties as *const ()),
        b"vkGetPhysicalDeviceProperties2" | b"vkGetPhysicalDeviceProperties2KHR" => {
            as_entry(get_physical_device_properties2 as *const ())
        }
        b"vkGetPhysicalDeviceMemoryProperties" => {
            as_entry(get_physical_device_memory_properties as *const ())
        }
        b"vkGetPhysicalDeviceMemoryProperties2" | b"vkGetPhysicalDeviceMemoryProperties2KHR" => {
            as_entry(get_physical_device_memory_properties2 as *const ())
        }
        b"vkGetPhysicalDeviceQueueFamilyProperties" => {
            as_entry(get_physical_device_queue_family_properties as *const ())
        }
        b"vkGetPhysicalDeviceQueueFamilyProperties2"
        | b"vkGetPhysicalDeviceQueueFamilyProperties2KHR" => {
            as_entry(get_physical_device_queue_family_properties2 as *const ())
        }
        b"vkGetPhysicalDeviceImageFormatProperties2"
        | b"vkGetPhysicalDeviceImageFormatProperties2KHR" => {
            as_entry(get_physical_device_image_format_properties2 as *const ())
        }
        b"vkCreateDevice" => as_entry(create_device as *const ()),
        b"vkGetDeviceProcAddr" => as_entry(get_device_proc_addr as *const ()),
        b"vkGetInstanceProcAddr" => as_entry(get_instance_proc_addr as *const ()),
        b"vkGetPhysicalDeviceInternalHandleNV" => {
            as_entry(crate::internal_handle::get_physical_device_internal_handle_nv as *const ())
        }
        b"vkEnumeratePhysicalDeviceShaderInstrumentationMetricsARM" => as_entry(
            crate::instrumentation::enumerate_physical_device_shader_instrumentation_metrics_arm
                as *const (),
        ),
        _ => None,
    }
}

#[unsafe(export_name = "vkGetDeviceProcAddr")]
pub unsafe extern "system" fn get_device_proc_addr(
    device: vk::Device,
    name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    if name.is_null() {
        return None;
    }
    initialize();
    let next = state::device_next(device)?;
    let next_pointer = unsafe { (next.get_device_proc_addr)(device, name) };
    next_pointer?;
    if let Some(entry) = crate::dispatch::device_entry(name) {
        return Some(entry);
    }
    crate::coverage::device_trap(unsafe { CStr::from_ptr(name) }.to_bytes()).or(next_pointer)
}

#[unsafe(export_name = "vkCreateInstance")]
pub unsafe extern "system" fn create_instance(
    create_info: *const vk::InstanceCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    instance: *mut vk::Instance,
) -> vk::Result {
    if create_info.is_null() || instance.is_null() {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    }
    let next_pointer = unsafe { (*create_info).p_next };
    let Some(link) = (unsafe { find_instance_link(next_pointer) }) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let link = unsafe { &*link };
    let Some(next_get_instance_proc_addr) = link.next_get_instance_proc_addr else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let next_get_physical_device_proc_addr = link.next_get_physical_device_proc_addr;
    let next_create: unsafe extern "system" fn(
        *const vk::InstanceCreateInfo<'_>,
        *const vk::AllocationCallbacks<'_>,
        *mut vk::Instance,
    ) -> vk::Result = unsafe {
        instance_function(
            next_get_instance_proc_addr,
            vk::Instance::null(),
            c"vkCreateInstance",
        )
    };
    unsafe { advance_instance_link(next_pointer) };
    let original_info = unsafe { *create_info };
    let mut extension_pointers: Vec<*const c_char> = Vec::new();
    let mut inject_extensions = false;
    let mut debug_utils = instance_enables_extension(&original_info, c"VK_EXT_debug_utils");
    if state::tables().capturing() {
        let count = original_info.enabled_extension_count as usize;
        if count == 0 || !original_info.pp_enabled_extension_names.is_null() {
            if count != 0 {
                extension_pointers.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(original_info.pp_enabled_extension_names, count)
                });
            }
            for extension in [c"VK_EXT_debug_utils", crate::driver_state::EXTENSION] {
                if instance_enables_extension(&original_info, extension) {
                    continue;
                }
                if unsafe {
                    crate::translate::instance_extension_supported(
                        next_get_instance_proc_addr,
                        extension,
                    )
                } {
                    if extension == c"VK_EXT_debug_utils" {
                        debug_utils = true;
                    }
                    extension_pointers.push(extension.as_ptr());
                    inject_extensions = true;
                }
            }
        }
    }
    let patched_info;
    let create_pointer = if inject_extensions {
        patched_info = vk::InstanceCreateInfo {
            enabled_extension_count: extension_pointers.len() as u32,
            pp_enabled_extension_names: extension_pointers.as_ptr(),
            ..original_info
        };
        &raw const patched_info
    } else {
        create_info
    };
    let result = unsafe { next_create(create_pointer, allocator, instance) };
    if result != vk::Result::SUCCESS {
        return result;
    }
    let created = unsafe { *instance };
    let info = &original_info;
    let api_version = application_api_version(info);
    let next = unsafe {
        crate::ffi::InstanceNext::load(
            next_get_instance_proc_addr,
            next_get_physical_device_proc_addr,
            created,
        )
    };
    state::register_instance_shared(created, next, api_version);
    if debug_utils && state::tables().capturing() {
        match unsafe { crate::diagnostic::create_messenger(next.get_instance_proc_addr, created) } {
            Some(messenger) => state::set_instance_debug_messenger(created, messenger),
            None => eprintln!("w lampas capture could not create a Vulkan debug utils messenger"),
        }
    }
    state::tables().push_meta_record(Record::Instance(InstanceInfo {
        api_version,
        enabled_layers: crate::translate::instance_layers(info),
        enabled_extensions: crate::translate::instance_extensions(info),
    }));
    state::tables().push_meta_record(Record::CaptureInfo(capture_info(info)));
    state::tables().push_meta_record(Record::CaptureEnvironment(
        lampas_core::CaptureEnvironment::current(),
    ));
    result
}

fn instance_enables_extension(info: &vk::InstanceCreateInfo<'_>, extension: &CStr) -> bool {
    let count = info.enabled_extension_count as usize;
    if count == 0 || info.pp_enabled_extension_names.is_null() {
        return false;
    }
    unsafe { std::slice::from_raw_parts(info.pp_enabled_extension_names, count) }
        .iter()
        .any(|name| {
            !name.is_null() && unsafe { CStr::from_ptr(*name) }.to_bytes() == extension.to_bytes()
        })
}

fn application_api_version(info: &vk::InstanceCreateInfo<'_>) -> u32 {
    if info.p_application_info.is_null() {
        vk::API_VERSION_1_0
    } else {
        unsafe { (*info.p_application_info).api_version }
    }
}

fn capture_info(info: &vk::InstanceCreateInfo<'_>) -> CaptureInfo {
    let application = if info.p_application_info.is_null() {
        None
    } else {
        Some(unsafe { &*info.p_application_info })
    };
    let (app_name, app_version, engine_name, engine_version) = match application {
        Some(application) => (
            crate::translate::c_string(application.p_application_name),
            application.application_version,
            crate::translate::c_string(application.p_engine_name),
            application.engine_version,
        ),
        None => (String::new(), 0, String::new(), 0),
    };
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    CaptureInfo {
        tool_version: lampas_core::VERSION.to_owned(),
        api_version: application_api_version(info),
        app_name,
        app_version,
        engine_name,
        engine_version,
        started_unix_seconds: started,
        process_id: std::process::id(),
        executable: std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
    }
}

pub unsafe extern "system" fn destroy_instance(
    instance: vk::Instance,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let next = state::instance_next(instance);
    if let Some(next) = next {
        if let Some(messenger) = state::take_instance_debug_messenger(instance) {
            unsafe {
                crate::diagnostic::destroy_messenger(
                    next.get_instance_proc_addr,
                    instance,
                    messenger,
                )
            };
        }
        unsafe { (next.destroy_instance)(instance, allocator) };
    }
    state::unregister_instance_shared(instance);
}

pub unsafe extern "system" fn enumerate_physical_devices(
    instance: vk::Instance,
    count: *mut u32,
    devices: *mut vk::PhysicalDevice,
) -> vk::Result {
    let Some(next) = state::instance_next(instance) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let result = unsafe { (next.enumerate_physical_devices)(instance, count, devices) };
    if result == vk::Result::SUCCESS && !count.is_null() && !devices.is_null() {
        let slice = unsafe { std::slice::from_raw_parts(devices, *count as usize) };
        state::register_physical_devices_shared(instance, slice.iter().copied());
        crate::driver_state::capture(instance, slice);
    }
    result
}

fn record_properties(
    physical_device: vk::PhysicalDevice,
    properties: &vk::PhysicalDeviceProperties,
) {
    let name = crate::translate::c_string(properties.device_name.as_ptr());
    let vendor_id = properties.vendor_id;
    let device_id = properties.device_id;
    let driver_version = properties.driver_version;
    let device_type = properties.device_type.as_raw() as u32;
    let api_version = properties.api_version;
    let limits = properties.limits;
    state::update_physical_device_shared(physical_device, |data| {
        let changed = data.name != name
            || data.vendor_id != vendor_id
            || data.device_id != device_id
            || data.driver_version != driver_version
            || data.device_type != device_type
            || data.api_version != api_version
            || data.query_period != limits.timestamp_period;
        data.name = name;
        data.vendor_id = vendor_id;
        data.device_id = device_id;
        data.driver_version = driver_version;
        data.device_type = device_type;
        data.api_version = api_version;
        data.query_period = limits.timestamp_period;
        data.noncoherent_atom = limits.non_coherent_atom_size.max(1);
        changed
    });
}

fn record_memory_properties(
    physical_device: vk::PhysicalDevice,
    properties: &vk::PhysicalDeviceMemoryProperties,
) {
    let heaps = crate::translate::memory_heaps(properties);
    let types = crate::translate::memory_types(properties);
    state::update_physical_device_shared(physical_device, |data| {
        let changed = data.memory_heaps != heaps || data.memory_types != types;
        data.memory_heaps = heaps;
        data.memory_types = types;
        changed
    });
}

fn record_queue_families(
    physical_device: vk::PhysicalDevice,
    families: &[vk::QueueFamilyProperties],
) {
    let translated = crate::translate::queue_family_properties(families);
    let valid_bits = families
        .iter()
        .map(|family| family.timestamp_valid_bits)
        .max()
        .unwrap_or(0);
    state::update_physical_device_shared(physical_device, |data| {
        let changed = data.queue_families != translated;
        data.queue_families = translated;
        data.query_valid_bits = valid_bits;
        changed
    });
}

fn record_device_identity(
    physical_device: vk::PhysicalDevice,
    driver: &vk::PhysicalDeviceDriverProperties<'_>,
    identity: &vk::PhysicalDeviceIDProperties<'_>,
) {
    let driver_name = crate::translate::c_string(driver.driver_name.as_ptr());
    let driver_info = crate::translate::c_string(driver.driver_info.as_ptr());
    let device_uuid = identity.device_uuid;
    let driver_uuid = identity.driver_uuid;
    state::update_physical_device_shared(physical_device, |data| {
        let changed = data.driver_name != driver_name
            || data.driver_info != driver_info
            || data.device_uuid != device_uuid
            || data.driver_uuid != driver_uuid;
        data.driver_name = driver_name;
        data.driver_info = driver_info;
        data.device_uuid = device_uuid;
        data.driver_uuid = driver_uuid;
        changed
    });
}

pub unsafe extern "system" fn get_physical_device_properties(
    physical_device: vk::PhysicalDevice,
    properties: *mut vk::PhysicalDeviceProperties,
) {
    let Some(instance) = state::instance_for_physical_device(physical_device) else {
        return;
    };
    let Some(next) = state::instance_next(instance) else {
        return;
    };
    unsafe { (next.get_physical_device_properties)(physical_device, properties) };
    if properties.is_null() {
        return;
    }
    record_properties(physical_device, unsafe { &*properties });
}

pub unsafe extern "system" fn get_physical_device_image_format_properties2(
    physical_device: vk::PhysicalDevice,
    format_info: *const c_void,
    properties: *mut c_void,
) -> vk::Result {
    let Some(instance) = state::instance_for_physical_device(physical_device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(next) = state::instance_next(instance) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let supported = unsafe {
        crate::translate::device_extension_supported(
            next.get_instance_proc_addr,
            instance,
            physical_device,
            c"VK_NV_ycbcr_image_mipmaps",
        )
    };
    let existing = if properties.is_null() {
        None
    } else {
        let body = unsafe { &*properties.cast::<vk::ImageFormatProperties2<'static>>() };
        unsafe {
            crate::ffi::chain_find::<lampas_model::vulkan::ycbcr_image_mipmaps::YcbcrImageMipmapsImageFormatPropertiesNv>(
                body.p_next,
                lampas_model::vulkan::ycbcr_image_mipmaps::STRUCTURE_TYPE_YCBCR_IMAGE_MIPMAPS_IMAGE_FORMAT_PROPERTIES_NV,
            )
        }
    };
    let mut probe =
        lampas_model::vulkan::ycbcr_image_mipmaps::YcbcrImageMipmapsImageFormatPropertiesNv {
            s_type: lampas_model::vulkan::ycbcr_image_mipmaps::STRUCTURE_TYPE_YCBCR_IMAGE_MIPMAPS_IMAGE_FORMAT_PROPERTIES_NV,
            p_next: std::ptr::null_mut(),
            multi_level_views: 0,
            multi_level_ycbcr_conversion: 0,
            precise_level_dimensions: 0,
        };
    let mut restore: Option<*mut c_void> = None;
    let mut injected = false;
    if supported && !properties.is_null() && existing.is_none() {
        let body = unsafe { &mut *properties.cast::<vk::ImageFormatProperties2<'static>>() };
        restore = Some(body.p_next);
        probe.p_next = body.p_next;
        body.p_next = (&raw mut probe).cast();
        injected = true;
    }
    let result = match next.get_physical_device_image_format_properties2 {
        Some(call) => unsafe { call(physical_device, format_info, properties) },
        None => {
            if properties.is_null() || format_info.is_null() {
                vk::Result::ERROR_INITIALIZATION_FAILED
            } else {
                let info =
                    unsafe { &*format_info.cast::<vk::PhysicalDeviceImageFormatInfo2<'static>>() };
                let body =
                    unsafe { &mut *properties.cast::<vk::ImageFormatProperties2<'static>>() };
                unsafe {
                    (next.get_physical_device_image_format_properties)(
                        physical_device,
                        info.format,
                        info.ty,
                        info.tiling,
                        info.usage,
                        info.flags,
                        &mut body.image_format_properties,
                    )
                }
            }
        }
    };
    if let Some(previous) = restore {
        let body = unsafe { &mut *properties.cast::<vk::ImageFormatProperties2<'static>>() };
        body.p_next = previous;
    }
    if supported && result == vk::Result::SUCCESS && !format_info.is_null() && !properties.is_null()
    {
        let source: Option<*const lampas_model::vulkan::ycbcr_image_mipmaps::YcbcrImageMipmapsImageFormatPropertiesNv> =
            if injected {
                Some(&raw const probe)
            } else {
                existing
            };
        if let Some(source) = source {
            let source = unsafe { &*source };
            let info =
                unsafe { &*format_info.cast::<vk::PhysicalDeviceImageFormatInfo2<'static>>() };
            state::record_ycbcr_image_mipmap_format(
                physical_device,
                lampas_model::vulkan::YcbcrImageMipmapFormat {
                    format: info.format.as_raw() as u32,
                    image_type: info.ty.as_raw() as u32,
                    tiling: info.tiling.as_raw() as u32,
                    usage: info.usage.as_raw(),
                    flags: info.flags.as_raw(),
                    pnext: crate::translate::image_format_query_pnext_key(info.p_next),
                    multi_level_views: source.multi_level_views != 0,
                    multi_level_ycbcr_conversion: source.multi_level_ycbcr_conversion != 0,
                    precise_level_dimensions: source.precise_level_dimensions != 0,
                },
            );
        }
    }
    result
}

pub unsafe extern "system" fn get_physical_device_properties2(
    physical_device: vk::PhysicalDevice,
    properties: *mut c_void,
) {
    let Some(instance) = state::instance_for_physical_device(physical_device) else {
        return;
    };
    let Some(next) = state::instance_next(instance) else {
        return;
    };
    match next.get_physical_device_properties2 {
        Some(call) => unsafe { call(physical_device, properties) },
        None => {
            if properties.is_null() {
                return;
            }
            let info = unsafe { &mut *properties.cast::<vk::PhysicalDeviceProperties2<'static>>() };
            unsafe { (next.get_physical_device_properties)(physical_device, &mut info.properties) };
        }
    }
    if properties.is_null() {
        return;
    }
    let info = unsafe { &*properties.cast::<vk::PhysicalDeviceProperties2<'static>>() };
    record_properties(physical_device, &info.properties);
    record_resolve_modes(physical_device, info.p_next);
    record_identity_chain(physical_device, info.p_next);
    record_extension_properties(physical_device, info.p_next);
}

fn record_extension_properties(physical_device: vk::PhysicalDevice, chain: *mut c_void) {
    use lampas_model::vulkan::binary::{
        PhysicalDevicePipelineBinaryPropertiesKhr,
        STRUCTURE_TYPE_PHYSICAL_DEVICE_PIPELINE_BINARY_PROPERTIES_KHR,
    };
    use lampas_model::vulkan::external_compute::{
        PhysicalDeviceExternalComputeQueuePropertiesNv,
        STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_COMPUTE_QUEUE_PROPERTIES_NV,
    };
    use lampas_model::vulkan::instrumentation::{
        PhysicalDeviceShaderInstrumentationPropertiesArm,
        STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_INSTRUMENTATION_PROPERTIES_ARM,
    };
    use lampas_model::vulkan::push_bank::{
        PhysicalDevicePushConstantBankPropertiesNv,
        STRUCTURE_TYPE_PHYSICAL_DEVICE_PUSH_CONSTANT_BANK_PROPERTIES_NV,
    };
    let push = unsafe {
        crate::ffi::chain_find::<PhysicalDevicePushConstantBankPropertiesNv>(
            chain,
            STRUCTURE_TYPE_PHYSICAL_DEVICE_PUSH_CONSTANT_BANK_PROPERTIES_NV,
        )
    }
    .map(|pointer| unsafe {
        lampas_model::vulkan::PushConstantBankProperties {
            max_graphics_push_constant_banks: (*pointer).max_graphics_push_constant_banks,
            max_compute_push_constant_banks: (*pointer).max_compute_push_constant_banks,
            max_graphics_push_data_banks: (*pointer).max_graphics_push_data_banks,
            max_compute_push_data_banks: (*pointer).max_compute_push_data_banks,
        }
    })
    .filter(|properties| {
        properties.max_graphics_push_constant_banks != 0
            || properties.max_compute_push_constant_banks != 0
            || properties.max_graphics_push_data_banks != 0
            || properties.max_compute_push_data_banks != 0
    });
    let binary = unsafe {
        crate::ffi::chain_find::<PhysicalDevicePipelineBinaryPropertiesKhr>(
            chain,
            STRUCTURE_TYPE_PHYSICAL_DEVICE_PIPELINE_BINARY_PROPERTIES_KHR,
        )
    }
    .map(|pointer| unsafe {
        let value = &*pointer;
        lampas_model::vulkan::PipelineBinaryProperties {
            internal_cache: value.pipeline_binary_internal_cache != 0,
            internal_cache_control: value.pipeline_binary_internal_cache_control != 0,
            prefers_internal_cache: value.pipeline_binary_prefers_internal_cache != 0,
            precompiled_internal_cache: value.pipeline_binary_precompiled_internal_cache != 0,
            compressed_data: value.pipeline_binary_compressed_data != 0,
        }
    });
    let instrumentation = unsafe {
        crate::ffi::chain_find::<PhysicalDeviceShaderInstrumentationPropertiesArm>(
            chain,
            STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_INSTRUMENTATION_PROPERTIES_ARM,
        )
    }
    .map(|pointer| unsafe {
        lampas_model::vulkan::ShaderInstrumentationProperties {
            num_metrics: (*pointer).num_metrics,
            per_basic_block_granularity: (*pointer).per_basic_block_granularity != 0,
        }
    })
    .filter(|properties| properties.num_metrics != 0 || properties.per_basic_block_granularity);
    let external_compute_queue = unsafe {
        crate::ffi::chain_find::<PhysicalDeviceExternalComputeQueuePropertiesNv>(
            chain,
            STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_COMPUTE_QUEUE_PROPERTIES_NV,
        )
    }
    .map(|pointer| unsafe {
        lampas_model::vulkan::ExternalComputeQueueProperties {
            external_data_size: (*pointer).external_data_size,
            max_external_queues: (*pointer).max_external_queues,
        }
    })
    .filter(|properties| properties.external_data_size != 0 || properties.max_external_queues != 0);
    let shader_tile_image = unsafe {
        crate::ffi::chain_find::<lampas_model::vulkan::shader_tile_image::PhysicalDeviceShaderTileImagePropertiesExt>(
            chain,
            lampas_model::vulkan::shader_tile_image::STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_TILE_IMAGE_PROPERTIES_EXT,
        )
    }
    .map(|pointer| unsafe {
        lampas_model::vulkan::ShaderTileImageProperties {
            coherent_read_accelerated: (*pointer).shader_tile_image_coherent_read_accelerated != 0,
            read_sample_from_pixel_rate_invocation: (*pointer)
                .shader_tile_image_read_sample_from_pixel_rate_invocation
                != 0,
            read_from_helper_invocation: (*pointer).shader_tile_image_read_from_helper_invocation
                != 0,
        }
    })
    .filter(|properties| {
        properties.coherent_read_accelerated
            || properties.read_sample_from_pixel_rate_invocation
            || properties.read_from_helper_invocation
    });
    let ray_tracing_invocation_reorder = unsafe {
        crate::ffi::chain_find::<lampas_model::vulkan::ray_tracing_invocation_reorder::PhysicalDeviceRayTracingInvocationReorderPropertiesExt>(
            chain,
            lampas_model::vulkan::ray_tracing_invocation_reorder::STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_INVOCATION_REORDER_PROPERTIES_EXT,
        )
    }
    .map(|pointer| lampas_model::vulkan::RayTracingInvocationReorderProperties {
        reordering_hint: unsafe { (*pointer).reordering_hint as u32 },
        max_shader_binding_table_record_index: Some(unsafe {
            (*pointer).max_shader_binding_table_record_index
        }),
    })
    .filter(|properties| {
        properties.reordering_hint != 0
            || properties
                .max_shader_binding_table_record_index
                .is_some_and(|index| index != 0)
    })
    .or_else(|| unsafe {
        crate::ffi::chain_find::<lampas_model::vulkan::ray_tracing_invocation_reorder::PhysicalDeviceRayTracingInvocationReorderPropertiesNv>(
            chain,
            lampas_model::vulkan::ray_tracing_invocation_reorder::STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_INVOCATION_REORDER_PROPERTIES_NV,
        )
    }
    .map(|pointer| lampas_model::vulkan::RayTracingInvocationReorderProperties {
        reordering_hint: unsafe { (*pointer).reordering_hint as u32 },
        max_shader_binding_table_record_index: None,
    }))
    .filter(|properties| properties.reordering_hint != 0);
    let shader_split_barrier = unsafe {
        crate::ffi::chain_find::<lampas_model::vulkan::split_barrier::PhysicalDeviceShaderSplitBarrierPropertiesExt>(
            chain,
            lampas_model::vulkan::split_barrier::STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_SPLIT_BARRIER_PROPERTIES_EXT,
        )
    }
    .map(|pointer| unsafe {
        lampas_model::vulkan::ShaderSplitBarrierProperties {
            reserved_shared_memory: (*pointer).split_barrier_reserved_shared_memory,
        }
    })
    .filter(|properties| properties.reserved_shared_memory != 0);
    let shader_abort = unsafe {
        crate::ffi::chain_find::<lampas_model::vulkan::shader_abort::PhysicalDeviceShaderAbortPropertiesKhr>(
            chain,
            lampas_model::vulkan::shader_abort::STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_ABORT_PROPERTIES_KHR,
        )
    }
    .map(|pointer| unsafe {
        lampas_model::vulkan::ShaderAbortProperties {
            max_message_size: (*pointer).max_shader_abort_message_size,
        }
    })
    .filter(|properties| properties.max_message_size != 0);
    state::update_physical_device_shared(physical_device, |data| {
        let changed = data.push_constant_bank != push
            || data.pipeline_binary != binary
            || data.shader_instrumentation != instrumentation
            || data.external_compute_queue != external_compute_queue
            || data.shader_tile_image != shader_tile_image
            || data.ray_tracing_invocation_reorder != ray_tracing_invocation_reorder
            || data.shader_split_barrier != shader_split_barrier
            || data.shader_abort != shader_abort;
        if push.is_some() {
            data.push_constant_bank = push;
        }
        if binary.is_some() {
            data.pipeline_binary = binary;
        }
        if instrumentation.is_some() {
            data.shader_instrumentation = instrumentation;
        }
        if external_compute_queue.is_some() {
            data.external_compute_queue = external_compute_queue;
        }
        if shader_tile_image.is_some() {
            data.shader_tile_image = shader_tile_image;
        }
        if ray_tracing_invocation_reorder.is_some() {
            data.ray_tracing_invocation_reorder = ray_tracing_invocation_reorder;
        }
        if shader_split_barrier.is_some() {
            data.shader_split_barrier = shader_split_barrier;
        }
        if shader_abort.is_some() {
            data.shader_abort = shader_abort;
        }
        changed
    });
}

fn probe_extension_properties(
    physical_device: vk::PhysicalDevice,
    instance: &crate::ffi::InstanceNext,
) {
    use lampas_model::vulkan::binary::{
        PhysicalDevicePipelineBinaryPropertiesKhr,
        STRUCTURE_TYPE_PHYSICAL_DEVICE_PIPELINE_BINARY_PROPERTIES_KHR,
    };
    use lampas_model::vulkan::external_compute::{
        PhysicalDeviceExternalComputeQueuePropertiesNv,
        STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_COMPUTE_QUEUE_PROPERTIES_NV,
    };
    use lampas_model::vulkan::instrumentation::{
        PhysicalDeviceShaderInstrumentationPropertiesArm,
        STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_INSTRUMENTATION_PROPERTIES_ARM,
    };
    use lampas_model::vulkan::push_bank::{
        PhysicalDevicePushConstantBankPropertiesNv,
        STRUCTURE_TYPE_PHYSICAL_DEVICE_PUSH_CONSTANT_BANK_PROPERTIES_NV,
    };
    if let Some(get_properties2) = instance.get_physical_device_properties2 {
        let mut push = PhysicalDevicePushConstantBankPropertiesNv {
            s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_PUSH_CONSTANT_BANK_PROPERTIES_NV,
            ..Default::default()
        };
        let mut binary = PhysicalDevicePipelineBinaryPropertiesKhr {
            s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_PIPELINE_BINARY_PROPERTIES_KHR,
            ..Default::default()
        };
        let mut instrumentation = PhysicalDeviceShaderInstrumentationPropertiesArm {
            s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_INSTRUMENTATION_PROPERTIES_ARM,
            ..Default::default()
        };
        let mut external_compute = PhysicalDeviceExternalComputeQueuePropertiesNv {
            s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_COMPUTE_QUEUE_PROPERTIES_NV,
            p_next: std::ptr::null_mut(),
            external_data_size: 0,
            max_external_queues: 0,
        };
        let mut tail: *mut c_void = std::ptr::null_mut();
        let supported = |name: &std::ffi::CStr| unsafe {
            crate::translate::device_extension_supported(
                instance.get_instance_proc_addr,
                instance.instance,
                physical_device,
                name,
            )
        };
        let mut shader_tile_image =
            lampas_model::vulkan::shader_tile_image::PhysicalDeviceShaderTileImagePropertiesExt {
                s_type: lampas_model::vulkan::shader_tile_image::STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_TILE_IMAGE_PROPERTIES_EXT,
                p_next: tail,
                ..Default::default()
            };
        if supported(c"VK_EXT_shader_tile_image") {
            shader_tile_image.p_next = tail;
            tail = (&raw mut shader_tile_image).cast();
        }
        let mut reorder_ext = lampas_model::vulkan::ray_tracing_invocation_reorder::PhysicalDeviceRayTracingInvocationReorderPropertiesExt {
            s_type: lampas_model::vulkan::ray_tracing_invocation_reorder::STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_INVOCATION_REORDER_PROPERTIES_EXT,
            p_next: tail,
            reordering_hint: 0,
            max_shader_binding_table_record_index: 0,
        };
        if supported(c"VK_EXT_ray_tracing_invocation_reorder") {
            reorder_ext.p_next = tail;
            tail = (&raw mut reorder_ext).cast();
        }
        let mut reorder_nv = lampas_model::vulkan::ray_tracing_invocation_reorder::PhysicalDeviceRayTracingInvocationReorderPropertiesNv {
            s_type: lampas_model::vulkan::ray_tracing_invocation_reorder::STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_INVOCATION_REORDER_PROPERTIES_NV,
            p_next: tail,
            reordering_hint: 0,
        };
        if supported(c"VK_NV_ray_tracing_invocation_reorder") {
            reorder_nv.p_next = tail;
            tail = (&raw mut reorder_nv).cast();
        }
        let mut split_barrier = lampas_model::vulkan::split_barrier::PhysicalDeviceShaderSplitBarrierPropertiesExt {
            s_type: lampas_model::vulkan::split_barrier::STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_SPLIT_BARRIER_PROPERTIES_EXT,
            p_next: tail,
            split_barrier_reserved_shared_memory: 0,
        };
        if supported(c"VK_EXT_shader_split_barrier") {
            split_barrier.p_next = tail;
            tail = (&raw mut split_barrier).cast();
        }
        let mut shader_abort = lampas_model::vulkan::shader_abort::PhysicalDeviceShaderAbortPropertiesKhr {
            s_type: lampas_model::vulkan::shader_abort::STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_ABORT_PROPERTIES_KHR,
            p_next: tail,
            max_shader_abort_message_size: 0,
        };
        if supported(c"VK_KHR_shader_abort") {
            shader_abort.p_next = tail;
            tail = (&raw mut shader_abort).cast();
        }
        external_compute.p_next = tail;
        instrumentation.p_next = (&raw mut external_compute).cast();
        binary.p_next = (&raw mut instrumentation).cast();
        push.p_next = (&raw mut binary).cast();
        let mut properties = vk::PhysicalDeviceProperties2 {
            p_next: (&raw mut push).cast(),
            ..Default::default()
        };
        unsafe { get_properties2(physical_device, (&raw mut properties).cast()) };
        record_extension_properties(physical_device, (&raw mut push).cast::<c_void>());
        if supported(c"VK_NV_ycbcr_image_mipmaps")
            && let Some(get_features2) = instance.get_physical_device_features2
        {
            let mut feature =
                lampas_model::vulkan::ycbcr_image_mipmaps::PhysicalDeviceYcbcrImageMipmapsFeaturesNv {
                    s_type: lampas_model::vulkan::ycbcr_image_mipmaps::STRUCTURE_TYPE_PHYSICAL_DEVICE_YCBCR_IMAGE_MIPMAPS_FEATURES_NV,
                    p_next: std::ptr::null_mut(),
                    ycbcr_image_mipmaps: 0,
                };
            let mut features = vk::PhysicalDeviceFeatures2 {
                p_next: (&raw mut feature).cast(),
                ..Default::default()
            };
            unsafe { get_features2(physical_device, (&raw mut features).cast()) };
            state::record_ycbcr_image_mipmaps_feature(
                physical_device,
                Some(lampas_model::vulkan::YcbcrImageMipmapsFeature {
                    supported: feature.ycbcr_image_mipmaps != 0,
                }),
            );
        }
    }
    if unsafe {
        crate::translate::device_extension_supported(
            instance.get_instance_proc_addr,
            instance.instance,
            physical_device,
            c"VK_ARM_shader_instrumentation",
        )
    } {
        crate::instrumentation::fetch_metrics(physical_device);
    }
}

fn record_identity_chain(physical_device: vk::PhysicalDevice, chain: *mut c_void) {
    let driver = unsafe {
        crate::ffi::chain_find::<vk::PhysicalDeviceDriverProperties<'_>>(
            chain.cast(),
            vk::StructureType::PHYSICAL_DEVICE_DRIVER_PROPERTIES.as_raw(),
        )
        .map(|pointer| &*pointer)
    };
    let identity = unsafe {
        crate::ffi::chain_find::<vk::PhysicalDeviceIDProperties<'_>>(
            chain.cast(),
            vk::StructureType::PHYSICAL_DEVICE_ID_PROPERTIES.as_raw(),
        )
        .map(|pointer| &*pointer)
    };
    let (Some(driver), Some(identity)) = (driver, identity) else {
        return;
    };
    record_device_identity(physical_device, driver, identity);
}

fn probe_device_identity(physical_device: vk::PhysicalDevice, next: &crate::ffi::InstanceNext) {
    let Some(get_properties2) = next.get_physical_device_properties2 else {
        return;
    };
    let api_version = state::physical_device_data(physical_device)
        .map(|data| data.api_version)
        .unwrap_or(0);
    let mut driver = vk::PhysicalDeviceDriverProperties::default();
    let mut identity = vk::PhysicalDeviceIDProperties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default();
    if api_version >= vk::API_VERSION_1_2 {
        driver.p_next = (&raw mut identity).cast();
        properties = properties.push_next(&mut driver);
    } else if api_version >= vk::API_VERSION_1_1 {
        properties = properties.push_next(&mut identity);
    } else {
        return;
    }
    unsafe { get_properties2(physical_device, (&raw mut properties).cast()) };
    record_device_identity(physical_device, &driver, &identity);
}

fn record_resolve_modes(physical_device: vk::PhysicalDevice, chain: *mut c_void) {
    let Some(pointer) = (unsafe {
        crate::ffi::chain_find::<vk::PhysicalDeviceDepthStencilResolveProperties>(
            chain.cast(),
            vk::StructureType::PHYSICAL_DEVICE_DEPTH_STENCIL_RESOLVE_PROPERTIES.as_raw(),
        )
    }) else {
        return;
    };
    let properties = unsafe { &*pointer };
    let depth = properties.supported_depth_resolve_modes.as_raw();
    let stencil = properties.supported_stencil_resolve_modes.as_raw();
    state::update_physical_device_shared(physical_device, |data| {
        let changed = data.depth_resolve_modes != depth
            || data.stencil_resolve_modes != stencil
            || !data.resolve_modes_known;
        data.depth_resolve_modes = depth;
        data.stencil_resolve_modes = stencil;
        data.resolve_modes_known = true;
        changed
    });
}

fn probe_resolve_modes(physical_device: vk::PhysicalDevice, next: &crate::ffi::InstanceNext) {
    let Some(get_properties2) = next.get_physical_device_properties2 else {
        return;
    };
    let mut resolve = vk::PhysicalDeviceDepthStencilResolveProperties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut resolve);
    unsafe { get_properties2(physical_device, (&raw mut properties).cast()) };
    let depth = resolve.supported_depth_resolve_modes.as_raw();
    let stencil = resolve.supported_stencil_resolve_modes.as_raw();
    state::update_physical_device_shared(physical_device, |data| {
        let changed = data.depth_resolve_modes != depth
            || data.stencil_resolve_modes != stencil
            || !data.resolve_modes_known;
        data.depth_resolve_modes = depth;
        data.stencil_resolve_modes = stencil;
        data.resolve_modes_known = true;
        changed
    });
}

pub unsafe extern "system" fn get_physical_device_memory_properties(
    physical_device: vk::PhysicalDevice,
    properties: *mut vk::PhysicalDeviceMemoryProperties,
) {
    let Some(instance) = state::instance_for_physical_device(physical_device) else {
        return;
    };
    let Some(next) = state::instance_next(instance) else {
        return;
    };
    unsafe { (next.get_physical_device_memory_properties)(physical_device, properties) };
    if properties.is_null() {
        return;
    }
    record_memory_properties(physical_device, unsafe { &*properties });
}

pub unsafe extern "system" fn get_physical_device_memory_properties2(
    physical_device: vk::PhysicalDevice,
    properties: *mut c_void,
) {
    let Some(instance) = state::instance_for_physical_device(physical_device) else {
        return;
    };
    let Some(next) = state::instance_next(instance) else {
        return;
    };
    match next.get_physical_device_memory_properties2 {
        Some(call) => unsafe { call(physical_device, properties) },
        None => {
            if properties.is_null() {
                return;
            }
            let info =
                unsafe { &mut *properties.cast::<vk::PhysicalDeviceMemoryProperties2<'static>>() };
            unsafe {
                (next.get_physical_device_memory_properties)(
                    physical_device,
                    &mut info.memory_properties,
                )
            };
        }
    }
    if properties.is_null() {
        return;
    }
    let info = unsafe { &*properties.cast::<vk::PhysicalDeviceMemoryProperties2<'static>>() };
    record_memory_properties(physical_device, &info.memory_properties);
}

pub unsafe extern "system" fn get_physical_device_queue_family_properties(
    physical_device: vk::PhysicalDevice,
    count: *mut u32,
    properties: *mut vk::QueueFamilyProperties,
) {
    let Some(instance) = state::instance_for_physical_device(physical_device) else {
        return;
    };
    let Some(next) = state::instance_next(instance) else {
        return;
    };
    unsafe {
        (next.get_physical_device_queue_family_properties)(physical_device, count, properties)
    };
    if properties.is_null() || count.is_null() {
        return;
    }
    record_queue_families(physical_device, unsafe {
        std::slice::from_raw_parts(properties, *count as usize)
    });
}

pub unsafe extern "system" fn get_physical_device_queue_family_properties2(
    physical_device: vk::PhysicalDevice,
    count: *mut u32,
    properties: *mut c_void,
) {
    let Some(instance) = state::instance_for_physical_device(physical_device) else {
        return;
    };
    let Some(next) = state::instance_next(instance) else {
        return;
    };
    let families: Vec<vk::QueueFamilyProperties> = match next
        .get_physical_device_queue_family_properties2
    {
        Some(call) => {
            unsafe { call(physical_device, count, properties) };
            if properties.is_null() || count.is_null() {
                return;
            }
            let entries = unsafe {
                std::slice::from_raw_parts(
                    properties.cast::<vk::QueueFamilyProperties2<'static>>(),
                    *count as usize,
                )
            };
            entries
                .iter()
                .map(|entry| entry.queue_family_properties)
                .collect()
        }
        None => {
            if count.is_null() {
                return;
            }
            if properties.is_null() {
                unsafe {
                    (next.get_physical_device_queue_family_properties)(
                        physical_device,
                        count,
                        std::ptr::null_mut(),
                    )
                };
                return;
            }
            let mut plain = vec![vk::QueueFamilyProperties::default(); unsafe { *count } as usize];
            unsafe {
                (next.get_physical_device_queue_family_properties)(
                    physical_device,
                    count,
                    plain.as_mut_ptr(),
                )
            };
            plain.truncate(unsafe { *count } as usize);
            let entries = unsafe {
                std::slice::from_raw_parts_mut(
                    properties.cast::<vk::QueueFamilyProperties2<'static>>(),
                    plain.len(),
                )
            };
            for (entry, family) in entries.iter_mut().zip(plain.iter().copied()) {
                entry.queue_family_properties = family;
            }
            plain
        }
    };
    if families.is_empty() {
        return;
    }
    record_queue_families(physical_device, &families);
}

pub unsafe extern "system" fn create_device(
    physical_device: vk::PhysicalDevice,
    create_info: *const vk::DeviceCreateInfo<'_>,
    allocator: *const vk::AllocationCallbacks<'_>,
    device: *mut vk::Device,
) -> vk::Result {
    if create_info.is_null() || device.is_null() {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    }
    let next_pointer = unsafe { (*create_info).p_next };
    let Some(link) = (unsafe { find_device_link(next_pointer) }) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let link = unsafe { &*link };
    let Some(next_get_instance_proc_addr) = link.next_get_instance_proc_addr else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(next_get_device_proc_addr) = link.next_get_device_proc_addr else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let next_create: unsafe extern "system" fn(
        vk::PhysicalDevice,
        *const vk::DeviceCreateInfo<'_>,
        *const vk::AllocationCallbacks<'_>,
        *mut vk::Device,
    ) -> vk::Result = unsafe {
        instance_function(
            next_get_instance_proc_addr,
            vk::Instance::null(),
            c"vkCreateDevice",
        )
    };
    let instance =
        state::instance_for_physical_device_shared(physical_device).and_then(state::instance_next);
    let Some(instance) = instance else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(instance_api_version) = state::instance_for_physical_device_shared(physical_device)
        .and_then(state::instance_api_version_shared)
    else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let original_info = create_info;
    let group_devices =
        crate::capability::device_group_physical_devices(unsafe { &*original_info })
            .unwrap_or_default();
    let mut device_physical_devices = group_devices.clone();
    if !device_physical_devices.contains(&physical_device) {
        device_physical_devices.push(physical_device);
    }
    state::register_physical_devices_shared(
        instance.instance,
        device_physical_devices.iter().copied(),
    );
    crate::driver_state::capture(instance.instance, &device_physical_devices);
    let device_api_version = state::physical_device_data(physical_device)
        .map(|data| data.api_version.min(instance_api_version))
        .unwrap_or(instance_api_version);
    let chain_state = unsafe { crate::translate::timeline_features_in_chain(&*original_info) };
    let timeline_extension = unsafe {
        crate::translate::device_extension_supported(
            instance.get_instance_proc_addr,
            instance.instance,
            physical_device,
            c"VK_KHR_timeline_semaphore",
        )
    };
    let timeline_core_probe = if device_api_version >= vk::API_VERSION_1_2 {
        instance
            .get_physical_device_features2
            .is_some_and(|features2| {
                crate::translate::timeline_semaphore_supported(physical_device, features2)
            })
    } else {
        false
    };
    let timeline_probe = timeline_extension || timeline_core_probe;
    let timeline_capable = match chain_state {
        Some(enabled) => enabled,
        None => timeline_probe,
    };
    let inject_timeline = timeline_capable && chain_state.is_none();
    let mut extra_extensions: Vec<&'static CStr> = Vec::new();
    if state::tables().capturing()
        && unsafe {
            crate::translate::device_extension_supported(
                instance.get_instance_proc_addr,
                instance.instance,
                physical_device,
                c"VK_KHR_calibrated_timestamps",
            )
        }
    {
        extra_extensions.push(c"VK_KHR_calibrated_timestamps");
    }
    if inject_timeline && device_api_version < vk::API_VERSION_1_2 {
        extra_extensions.push(c"VK_KHR_timeline_semaphore");
    }
    let patch = unsafe {
        crate::translate::patched_device_create(&*original_info, &extra_extensions, inject_timeline)
    };
    let reserved_external_compute_queues =
        crate::external_compute::device_create_info(unsafe { &*original_info });
    let create_info = match &patch {
        Some(patched) => patched.as_info(),
        None => create_info,
    };
    let physical_device_index = state::physical_device_index_shared(physical_device);
    let group_physical_devices: Vec<u32> = group_devices
        .iter()
        .map(|device| state::physical_device_index_shared(*device))
        .collect();
    let set_device_loader_data =
        unsafe { crate::ffi::find_device_loader_data_callback(next_pointer) };
    let extensions = crate::translate::device_extensions(unsafe { &*original_info });
    let features_chain = crate::feature::FeatureChain::read(unsafe { &*original_info });
    for &physical in &device_physical_devices {
        let mut properties = vk::PhysicalDeviceProperties::default();
        unsafe { (instance.get_physical_device_properties)(physical, &mut properties) };
        record_properties(physical, &properties);
        let mut family_count = 0u32;
        unsafe {
            (instance.get_physical_device_queue_family_properties)(
                physical,
                &mut family_count,
                std::ptr::null_mut(),
            )
        };
        if family_count > 0 {
            let mut families = vec![vk::QueueFamilyProperties::default(); family_count as usize];
            unsafe {
                (instance.get_physical_device_queue_family_properties)(
                    physical,
                    &mut family_count,
                    families.as_mut_ptr(),
                )
            };
            families.truncate(family_count as usize);
            record_queue_families(physical, &families);
        }
        let mut memory = vk::PhysicalDeviceMemoryProperties::default();
        unsafe { (instance.get_physical_device_memory_properties)(physical, &mut memory) };
        record_memory_properties(physical, &memory);
        probe_device_identity(physical, &instance);
        probe_extension_properties(physical, &instance);
        let needs_resolve_modes = {
            state::physical_device_data(physical).is_none_or(|data| {
                !data.resolve_modes_known && data.api_version >= vk::API_VERSION_1_2
            })
        };
        if needs_resolve_modes {
            probe_resolve_modes(physical, &instance);
        }
    }
    let families = crate::translate::device_queues(unsafe { &*create_info });
    let mut features = crate::translate::device_features(unsafe { &*original_info });
    if let Some(data) = state::physical_device_data(physical_device) {
        features.depth_resolve_modes = data.depth_resolve_modes;
        features.stencil_resolve_modes = data.stencil_resolve_modes;
    }
    unsafe { advance_device_link(next_pointer) };
    let mut result = unsafe { next_create(physical_device, create_info, allocator, device) };
    let mut injected_failed = false;
    if result != vk::Result::SUCCESS && inject_timeline {
        result = unsafe { next_create(physical_device, original_info, allocator, device) };
        injected_failed = true;
    }
    if result != vk::Result::SUCCESS {
        return result;
    }
    let timeline_capable = timeline_capable && !injected_failed;
    let created = unsafe { *device };
    crate::capability::audit_device_create(unsafe { &*original_info });
    let next = unsafe { crate::ffi::DeviceNext::load(next_get_device_proc_addr, created) };
    let next = std::sync::Arc::new(next);
    let ash = std::sync::Arc::new(unsafe {
        ash::Device::load_with(
            |name| {
                let pointer = (next.get_device_proc_addr)(created, name.as_ptr());
                pointer.map_or(std::ptr::null(), |function| {
                    function as *const std::ffi::c_void
                })
            },
            created,
        )
    });
    state::register_device_shared(
        created,
        DeviceData {
            next: std::sync::Arc::clone(&next),
            instance,
            physical_device,
            set_device_loader_data,
            features,
            ash,
            sync: std::sync::Arc::new(crate::timelines::DeviceSync::new(timeline_capable)),
            index: u32::MAX,
        },
        DeviceInfo {
            physical_device: physical_device_index,
            group_physical_devices,
            api_version: device_api_version,
            flags: unsafe { (*original_info).flags.as_raw() },
            reserved_external_compute_queues,
            enabled_extensions: extensions,
            enabled_features: features_chain.blocks,
            unknown_features: features_chain.unknown,
            queue_families: families,
        },
    );
    state::attach_device(created, std::sync::Arc::clone(&next));
    register_device_queues(created, unsafe { &*original_info }, next);
    result
}

fn register_device_queues(
    device: vk::Device,
    info: &vk::DeviceCreateInfo<'_>,
    next: std::sync::Arc<crate::ffi::DeviceNext>,
) {
    if info.p_queue_create_infos.is_null() || info.queue_create_info_count == 0 {
        return;
    }
    let physical = state::physical_device_of_shared(device);
    let queue_count_of = |family: u32| -> u32 {
        physical
            .and_then(state::physical_device_data)
            .and_then(|data| {
                data.queue_families
                    .iter()
                    .find(|entry| entry.index == family)
                    .map(|entry| entry.queue_count)
            })
            .unwrap_or(0)
    };
    let creates = unsafe {
        std::slice::from_raw_parts(
            info.p_queue_create_infos,
            info.queue_create_info_count as usize,
        )
    };
    let device_handle = device.as_raw() as usize;
    let mut next_index: std::collections::BTreeMap<u32, u32> = std::collections::BTreeMap::new();
    for create in creates {
        let available = queue_count_of(create.queue_family_index);
        let base = *next_index.entry(create.queue_family_index).or_insert(0);
        for local in 0..create.queue_count {
            let index = base.saturating_add(local);
            if index >= available {
                break;
            }
            let mut queue = vk::Queue::null();
            if create.flags.as_raw() == 0 {
                unsafe {
                    (next.get_device_queue)(device, create.queue_family_index, index, &mut queue)
                };
            } else {
                let Some(get_queue2) =
                    state::next_function(next.get_device_queue2, "vkGetDeviceQueue2")
                else {
                    return;
                };
                let info = vk::DeviceQueueInfo2::default()
                    .flags(create.flags)
                    .queue_family_index(create.queue_family_index)
                    .queue_index(index);
                unsafe { get_queue2(device, &info, &mut queue) };
            }
            if queue.is_null() {
                continue;
            }
            state::register_queue_shared(
                queue,
                create.queue_family_index,
                index,
                std::sync::Arc::clone(&next),
                device_handle,
            );
        }
        next_index.insert(
            create.queue_family_index,
            base.saturating_add(create.queue_count),
        );
    }
}

pub unsafe extern "system" fn destroy_device(
    device: vk::Device,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let queue = {
        let layer = state::layer();
        layer
            .queue_for_device(device.as_raw() as usize, None)
            .map(|entry| entry.0)
    };
    let _stage = crate::order::stage_gate();
    let flushed = {
        let order = crate::order::submission_order();
        let job = state::layer().prepare_flush(queue);
        drop(order);
        match job {
            Some(job) => {
                let _ = crate::queue::ordered_stage(Some(job));
                true
            }
            None => false,
        }
    };
    if flushed {
        state::complete_capture();
    }
    for semaphore in state::take_relay_semaphores(device.as_raw() as usize) {
        unsafe {
            (next.destroy_semaphore)(
                device,
                vk::Semaphore::from_raw(semaphore as u64),
                std::ptr::null(),
            )
        };
    }
    unsafe { (next.destroy_device)(device, allocator) };
    state::detach_device(device);
    state::unregister_device_shared(device);
}

fn fill_c_string<const N: usize>(target: &mut [c_char; N], text: &str) {
    let bytes = text.as_bytes();
    let length = bytes.len().min(N.saturating_sub(1));
    for (slot, byte) in target.iter_mut().zip(&bytes[..length]) {
        *slot = *byte as c_char;
    }
}

fn layer_spec_version() -> u32 {
    let mut parts = crate::host::LAYER_API_VERSION.split('.');
    let major = parts
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(1);
    let minor = parts
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(4);
    let patch = parts
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(0);
    vk::make_api_version(0, major, minor, patch)
}

fn layer_properties() -> vk::LayerProperties {
    let mut properties = vk::LayerProperties::default();
    fill_c_string(&mut properties.layer_name, crate::host::LAYER_NAME);
    fill_c_string(&mut properties.description, crate::host::LAYER_DESCRIPTION);
    properties.spec_version = layer_spec_version();
    properties.implementation_version = crate::host::LAYER_IMPLEMENTATION_VERSION
        .parse()
        .unwrap_or(1);
    properties
}

fn write_layer_properties(count: *mut u32, properties: *mut vk::LayerProperties) -> vk::Result {
    if count.is_null() {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    }
    if properties.is_null() {
        unsafe { *count = 1 };
        return vk::Result::SUCCESS;
    }
    let capacity = unsafe { *count };
    unsafe { *count = 1 };
    if capacity < 1 {
        return vk::Result::INCOMPLETE;
    }
    unsafe { *properties = layer_properties() };
    vk::Result::SUCCESS
}

#[unsafe(export_name = "vkEnumerateInstanceLayerProperties")]
unsafe extern "system" fn enumerate_instance_layer_properties(
    count: *mut u32,
    properties: *mut vk::LayerProperties,
) -> vk::Result {
    write_layer_properties(count, properties)
}

#[unsafe(export_name = "vkEnumerateDeviceLayerProperties")]
unsafe extern "system" fn enumerate_device_layer_properties(
    _physical_device: vk::PhysicalDevice,
    count: *mut u32,
    properties: *mut vk::LayerProperties,
) -> vk::Result {
    write_layer_properties(count, properties)
}

#[unsafe(export_name = "vkEnumerateInstanceExtensionProperties")]
unsafe extern "system" fn enumerate_instance_extension_properties(
    layer_name: *const c_char,
    count: *mut u32,
    properties: *mut vk::ExtensionProperties,
) -> vk::Result {
    let _ = properties;
    if layer_name.is_null() {
        return vk::Result::ERROR_LAYER_NOT_PRESENT;
    }
    let name = unsafe { CStr::from_ptr(layer_name) };
    if name.to_bytes() == crate::host::LAYER_NAME.as_bytes() {
        if !count.is_null() {
            unsafe { *count = 0 };
        }
        return vk::Result::SUCCESS;
    }
    vk::Result::ERROR_LAYER_NOT_PRESENT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_layer_introspection_lists_the_single_capture_layer() {
        let mut count = 0u32;
        assert_eq!(
            write_layer_properties(&mut count, std::ptr::null_mut()),
            vk::Result::SUCCESS
        );
        assert_eq!(count, 1);
        let mut properties = vk::LayerProperties::default();
        let mut capacity = 1u32;
        assert_eq!(
            write_layer_properties(&mut capacity, &mut properties),
            vk::Result::SUCCESS
        );
        assert_eq!(capacity, 1);
        assert_eq!(properties.spec_version, layer_spec_version());
        assert_eq!(properties.implementation_version, 1);
        let name = unsafe { CStr::from_ptr(properties.layer_name.as_ptr()) };
        assert_eq!(name.to_str().unwrap(), crate::host::LAYER_NAME);
        let description = unsafe { CStr::from_ptr(properties.description.as_ptr()) };
        assert_eq!(
            description.to_str().unwrap(),
            crate::host::LAYER_DESCRIPTION
        );
        let mut empty = vk::LayerProperties::default();
        let mut zero = 0u32;
        assert_eq!(
            write_layer_properties(&mut zero, &mut empty),
            vk::Result::INCOMPLETE
        );
        assert_eq!(zero, 1);
    }
}
