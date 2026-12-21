#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ash::vk;

const STRUCTURE_TYPE_PHYSICAL_DEVICE_FAULT_FEATURES_KHR: i32 = 1_000_573_000;
const STRUCTURE_TYPE_DEVICE_FAULT_INFO_KHR: i32 = 1_000_573_002;
const STRUCTURE_TYPE_DEVICE_FAULT_DEBUG_INFO_KHR: i32 = 1_000_573_003;
const STRUCTURE_TYPE_DEVICE_FAULT_SHADER_ABORT_MESSAGE_INFO_KHR: i32 = 1_000_233_001;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_ABORT_FEATURES_KHR: i32 = 1_000_233_000;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_CONSTANT_DATA_FEATURES_KHR: i32 = 1_000_231_000;

#[repr(C)]
struct Feature {
    s_type: i32,
    p_next: *mut c_void,
    enabled: u32,
}

#[repr(C)]
struct FaultFeatures {
    s_type: i32,
    p_next: *mut c_void,
    device_fault: u32,
    device_fault_vendor_binary: u32,
}

#[repr(C)]
struct DeviceFaultInfoKhr {
    s_type: i32,
    p_next: *mut c_void,
    flags: u32,
    group_id: u64,
    description: [u8; 256],
    fault_address_info: [u8; 24],
    instruction_address_info: [u8; 24],
    vendor_info: [u8; 272],
}

impl Default for DeviceFaultInfoKhr {
    fn default() -> Self {
        Self {
            s_type: STRUCTURE_TYPE_DEVICE_FAULT_INFO_KHR,
            p_next: std::ptr::null_mut(),
            flags: 0,
            group_id: 0,
            description: [0; 256],
            fault_address_info: [0; 24],
            instruction_address_info: [0; 24],
            vendor_info: [0; 272],
        }
    }
}

#[repr(C)]
struct DeviceFaultDebugInfoKhr {
    s_type: i32,
    p_next: *mut c_void,
    vendor_binary_size: u32,
    p_vendor_binary_data: *mut c_void,
}

#[repr(C)]
struct DeviceFaultShaderAbortMessageInfoKhr {
    s_type: i32,
    p_next: *mut c_void,
    message_data_size: u64,
    p_message_data: *mut c_void,
}

type FnGetDeviceFaultReportsKhr =
    unsafe extern "system" fn(vk::Device, u64, *mut u32, *mut DeviceFaultInfoKhr) -> vk::Result;
type FnGetDeviceFaultDebugInfoKhr =
    unsafe extern "system" fn(vk::Device, *mut DeviceFaultDebugInfoKhr) -> vk::Result;

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
}

fn find_physical(instance: &ash::Instance) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        for (index, family) in families.iter().enumerate() {
            if family.queue_count >= 1 && family.queue_flags.contains(vk::QueueFlags::COMPUTE) {
                return Ok(Found {
                    physical,
                    queue_family: index as u32,
                });
            }
        }
    }
    Err("trace unsupported: no compute-capable Vulkan device".to_owned())
}

fn prepend(tail: *mut c_void, feature: *mut c_void) -> *mut c_void {
    let header = feature.cast::<Feature>();
    unsafe { (*header).p_next = tail };
    feature
}

fn load_function<F: Copy>(
    instance: &ash::Instance,
    device: vk::Device,
    name: &std::ffi::CStr,
) -> Result<F, String> {
    let pointer = unsafe { instance.get_device_proc_addr(device, name.as_ptr()) }
        .ok_or_else(|| format!("missing Vulkan command {}", name.to_string_lossy()))?;
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}

fn run() -> Result<(), String> {
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-shader-abort-probe")
        .application_version(1)
        .api_version(vk::API_VERSION_1_3);
    let instance = unsafe {
        entry.create_instance(
            &vk::InstanceCreateInfo::default().application_info(&application),
            None,
        )
    }
    .map_err(|error| format!("vkCreateInstance: {error}"))?;
    let found = find_physical(&instance)?;
    let properties = unsafe { instance.enumerate_device_extension_properties(found.physical) }
        .map_err(|error| format!("device extensions: {error}"))?;
    let has_extension = |name: &std::ffi::CStr| {
        properties
            .iter()
            .any(|property| property.extension_name_as_c_str() == Ok(name))
    };
    for extension in [
        c"VK_KHR_device_fault",
        c"VK_KHR_shader_abort",
        c"VK_KHR_shader_constant_data",
    ] {
        if !has_extension(extension) {
            return Err(format!(
                "trace unsupported: missing {}",
                extension.to_string_lossy()
            ));
        }
    }
    let mut shader_abort = Feature {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_ABORT_FEATURES_KHR,
        p_next: std::ptr::null_mut(),
        enabled: 0,
    };
    let mut constant_data = Feature {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_CONSTANT_DATA_FEATURES_KHR,
        p_next: std::ptr::null_mut(),
        enabled: 0,
    };
    let mut fault = FaultFeatures {
        s_type: STRUCTURE_TYPE_PHYSICAL_DEVICE_FAULT_FEATURES_KHR,
        p_next: std::ptr::null_mut(),
        device_fault: 0,
        device_fault_vendor_binary: 0,
    };
    let mut tail = std::ptr::null_mut();
    tail = prepend(tail, (&raw mut constant_data).cast());
    tail = prepend(tail, (&raw mut shader_abort).cast());
    tail = prepend(tail, (&raw mut fault).cast());
    let mut features = vk::PhysicalDeviceFeatures2 {
        p_next: tail,
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(found.physical, &mut features) };
    if shader_abort.enabled == 0 || constant_data.enabled == 0 || fault.device_fault == 0 {
        return Err("trace unsupported: VK_KHR_shader_abort features are not supported".to_owned());
    }
    shader_abort.enabled = 1;
    constant_data.enabled = 1;
    fault.device_fault = 1;
    fault.device_fault_vendor_binary = 0;
    fault.p_next = std::ptr::null_mut();
    constant_data.p_next = (&raw mut fault).cast();
    shader_abort.p_next = (&raw mut constant_data).cast();
    let priorities = [1.0f32];
    let queue_create = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities)];
    let extensions = [
        c"VK_KHR_device_fault".as_ptr(),
        c"VK_KHR_shader_abort".as_ptr(),
        c"VK_KHR_shader_constant_data".as_ptr(),
    ];
    let device_create = vk::DeviceCreateInfo {
        p_next: (&raw mut shader_abort).cast(),
        ..Default::default()
    }
    .queue_create_infos(&queue_create)
    .enabled_extension_names(&extensions);
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let shader_directory = PathBuf::from(
        std::env::var_os("LAMPAS_PROBE_SHADER_DIR")
            .ok_or_else(|| "LAMPAS_PROBE_SHADER_DIR is not set".to_owned())?,
    );
    let shader_path = shader_directory.join("shader_abort.comp.spv");
    let shader_bytes = std::fs::read(&shader_path)
        .map_err(|error| format!("read {}: {error}", shader_path.display()))?;
    if !shader_bytes.len().is_multiple_of(4) {
        return Err("shader length is not a multiple of four".to_owned());
    }
    let shader_words: Vec<u32> = shader_bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect();
    let shader_module = unsafe {
        device.create_shader_module(
            &vk::ShaderModuleCreateInfo::default().code(&shader_words),
            None,
        )
    }
    .map_err(|error| format!("shader module: {error}"))?;
    let layout =
        unsafe { device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default(), None) }
            .map_err(|error| format!("pipeline layout: {error}"))?;
    let pipeline = unsafe {
        device.create_compute_pipelines(
            vk::PipelineCache::null(),
            &[vk::ComputePipelineCreateInfo::default()
                .stage(
                    vk::PipelineShaderStageCreateInfo::default()
                        .stage(vk::ShaderStageFlags::COMPUTE)
                        .module(shader_module)
                        .name(c"main"),
                )
                .layout(layout)],
            None,
        )
    }
    .map_err(|(_, error)| format!("compute pipeline: {error}"))?
    .into_iter()
    .next()
    .ok_or_else(|| "compute pipeline list is empty".to_owned())?;
    let command_pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default().queue_family_index(found.queue_family),
            None,
        )
    }
    .map_err(|error| format!("command pool: {error}"))?;
    let command_buffer = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("command buffer: {error}"))?[0];
    unsafe {
        device
            .begin_command_buffer(
                command_buffer,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .map_err(|error| format!("begin command buffer: {error}"))?;
        device.cmd_bind_pipeline(command_buffer, vk::PipelineBindPoint::COMPUTE, pipeline);
        device.cmd_dispatch(command_buffer, 1, 1, 1);
        device
            .end_command_buffer(command_buffer)
            .map_err(|error| format!("end command buffer: {error}"))?;
    }
    let control = std::env::var_os("LAMPAS_CONTROL_DIR")
        .ok_or_else(|| "LAMPAS_CONTROL_DIR is not set".to_owned())?;
    let request = PathBuf::from(control).join("request.bin");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !request.is_file() {
        if Instant::now() >= deadline {
            return Err("capture request did not arrive".to_owned());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let submit = vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&command_buffer));
    unsafe { device.queue_submit(queue, &[submit], vk::Fence::null()) }
        .map_err(|error| format!("submit: {error}"))?;
    let reports: FnGetDeviceFaultReportsKhr =
        load_function(&instance, device.handle(), c"vkGetDeviceFaultReportsKHR")?;
    let mut count = 1u32;
    let mut info = DeviceFaultInfoKhr::default();
    let _ = unsafe { reports(device.handle(), 2_000_000_000, &mut count, &mut info) };
    let debug_info: FnGetDeviceFaultDebugInfoKhr =
        load_function(&instance, device.handle(), c"vkGetDeviceFaultDebugInfoKHR")?;
    let mut abort = DeviceFaultShaderAbortMessageInfoKhr {
        s_type: STRUCTURE_TYPE_DEVICE_FAULT_SHADER_ABORT_MESSAGE_INFO_KHR,
        p_next: std::ptr::null_mut(),
        message_data_size: 0,
        p_message_data: std::ptr::null_mut(),
    };
    let mut debug = DeviceFaultDebugInfoKhr {
        s_type: STRUCTURE_TYPE_DEVICE_FAULT_DEBUG_INFO_KHR,
        p_next: (&raw mut abort).cast(),
        vendor_binary_size: 0,
        p_vendor_binary_data: std::ptr::null_mut(),
    };
    let _ = unsafe { debug_info(device.handle(), &mut debug) };
    let mut message = Vec::new();
    if abort.message_data_size > 0 {
        let size = usize::try_from(abort.message_data_size).unwrap_or(0);
        if size > 0 && size <= 1 << 20 {
            message.resize(size, 0);
            abort.p_message_data = message.as_mut_ptr().cast();
            let _ = unsafe { debug_info(device.handle(), &mut debug) };
            let _ = abort.p_message_data;
        }
    }
    let _ = unsafe { device.queue_wait_idle(queue) };
    let _ = unsafe { device.device_wait_idle() };
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("probe error: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}
