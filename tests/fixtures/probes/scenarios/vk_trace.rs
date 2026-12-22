use crate::spirv;
use crate::support::{Window, pump_messages, running};
use std::ffi::{CStr, c_void};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

use ash::vk;
const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;

struct Found {
    physical: vk::PhysicalDevice,
    queue_family: u32,
}

struct CooperativeConfig {
    rows: u32,
    columns: u32,
    depth: u32,
    subgroup_size: u32,
}

fn select_cooperative_config(
    entry: &ash::Entry,
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Result<CooperativeConfig, String> {
    let cooperative = ash::khr::cooperative_matrix::Instance::new(entry, instance);
    let properties_fn = cooperative
        .fp()
        .get_physical_device_cooperative_matrix_properties_khr;
    let mut count = 0u32;
    let result = unsafe { properties_fn(physical, &mut count, std::ptr::null_mut()) };
    if result != vk::Result::SUCCESS {
        return Err(format!("cooperative matrix properties: {result:?}"));
    }
    let mut properties = vec![vk::CooperativeMatrixPropertiesKHR::default(); count as usize];
    if count > 0 {
        let result = unsafe { properties_fn(physical, &mut count, properties.as_mut_ptr()) };
        if result != vk::Result::SUCCESS {
            return Err(format!("cooperative matrix properties: {result:?}"));
        }
        properties.truncate(count as usize);
    }
    let property = properties
        .into_iter()
        .find(|property| {
            property.m_size > 0
                && property.n_size > 0
                && property.k_size > 0
                && property.k_size.is_multiple_of(2)
                && property.a_type == vk::ComponentTypeKHR::FLOAT16
                && property.b_type == vk::ComponentTypeKHR::FLOAT16
                && property.c_type == vk::ComponentTypeKHR::FLOAT16
                && property.result_type == vk::ComponentTypeKHR::FLOAT16
                && property.scope == vk::ScopeKHR::SUBGROUP
        })
        .ok_or_else(|| {
            "trace unsupported: no subgroup Float16 cooperative matrix property".to_owned()
        })?;
    let mut subgroup = vk::PhysicalDeviceSubgroupProperties::default();
    let mut properties2 = vk::PhysicalDeviceProperties2::default().push_next(&mut subgroup);
    unsafe { instance.get_physical_device_properties2(physical, &mut properties2) };
    if subgroup.subgroup_size == 0 {
        return Err("trace unsupported: subgroup size is zero".to_owned());
    }
    Ok(CooperativeConfig {
        rows: property.m_size,
        columns: property.n_size,
        depth: property.k_size,
        subgroup_size: subgroup.subgroup_size,
    })
}

fn supports_extension(instance: &ash::Instance, physical: vk::PhysicalDevice, name: &CStr) -> bool {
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
    required_extension: Option<&CStr>,
) -> Result<Found, String> {
    let physicals = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| format!("enumerate physical devices: {error}"))?;
    for physical in physicals {
        if let Some(extension) = required_extension
            && !supports_extension(instance, physical, extension)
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
    match required_extension {
        Some(extension) => Err(format!(
            "trace unsupported: no physical device exposes graphics presentation with {}",
            extension.to_string_lossy()
        )),
        None => {
            Err("trace unsupported: no physical device exposes graphics presentation".to_owned())
        }
    }
}

#[repr(C)]
struct PushConstantBankInfoRaw {
    s_type: i32,
    p_next: *const c_void,
    bank: u32,
}

#[repr(C)]
struct FeatureBlock<const N: usize> {
    s_type: i32,
    p_next: *mut std::ffi::c_void,
    flags: [u32; N],
}

impl<const N: usize> FeatureBlock<N> {
    fn link(&mut self, tail: *mut std::ffi::c_void) -> *mut std::ffi::c_void {
        self.p_next = tail;
        (self as *mut Self).cast()
    }
}

#[repr(C)]
struct GpaSessionCreateInfo {
    s_type: i32,
    p_next: *const c_void,
    secondary_copy_source: u64,
}

#[repr(C)]
struct GpaPerfCounter {
    block_type: i32,
    block_instance: u32,
    event_id: u32,
}

#[repr(C)]
struct GpaSampleBeginInfo {
    s_type: i32,
    p_next: *const c_void,
    sample_type: i32,
    sample_internal_operations: u32,
    cache_flush_on_counter_collection: u32,
    sq_shader_mask_enable: u32,
    sq_shader_mask: u32,
    perf_counter_count: u32,
    p_perf_counters: *const GpaPerfCounter,
    streaming_perf_trace_sample_interval: u32,
    perf_counter_device_memory_limit: u64,
    sq_thread_trace_enable: u32,
    sq_thread_trace_suppress_instruction_tokens: u32,
    sq_thread_trace_device_memory_limit: u64,
    timing_pre_sample: u32,
    timing_post_sample: u32,
}

type FnCreateGpaSession = unsafe extern "system" fn(
    vk::Device,
    *const GpaSessionCreateInfo,
    *const vk::AllocationCallbacks<'_>,
    *mut u64,
) -> vk::Result;
type FnDestroyGpaSession =
    unsafe extern "system" fn(vk::Device, u64, *const vk::AllocationCallbacks<'_>);
type FnCmdBeginGpaSession = unsafe extern "system" fn(vk::CommandBuffer, u64) -> vk::Result;
type FnCmdBeginGpaSample = unsafe extern "system" fn(
    vk::CommandBuffer,
    u64,
    *const GpaSampleBeginInfo,
    *mut u32,
) -> vk::Result;
type FnCmdEndGpaSample = unsafe extern "system" fn(vk::CommandBuffer, u64, u32);
type FnGetGpaSessionStatus = unsafe extern "system" fn(vk::Device, u64) -> vk::Result;
type FnGetGpaSessionResults =
    unsafe extern "system" fn(vk::Device, u64, u32, *mut usize, *mut c_void) -> vk::Result;
type FnResetGpaSession = unsafe extern "system" fn(vk::Device, u64) -> vk::Result;

struct GpaApi {
    create_session: FnCreateGpaSession,
    destroy_session: FnDestroyGpaSession,
    cmd_begin_session: FnCmdBeginGpaSession,
    cmd_end_session: FnCmdBeginGpaSession,
    cmd_begin_sample: FnCmdBeginGpaSample,
    cmd_end_sample: FnCmdEndGpaSample,
    get_status: FnGetGpaSessionStatus,
    get_results: FnGetGpaSessionResults,
    reset_session: FnResetGpaSession,
}

fn load_gpa(instance: &ash::Instance, device: vk::Device) -> Result<GpaApi, String> {
    let load = |name: &CStr| -> Result<*const c_void, String> {
        unsafe { instance.get_device_proc_addr(device, name.as_ptr()) }
            .map(|pointer| pointer as *const () as *const c_void)
            .ok_or_else(|| format!("{} is unavailable", name.to_string_lossy()))
    };
    unsafe {
        Ok(GpaApi {
            create_session: std::mem::transmute::<*const c_void, FnCreateGpaSession>(load(
                c"vkCreateGpaSessionAMD",
            )?),
            destroy_session: std::mem::transmute::<*const c_void, FnDestroyGpaSession>(load(
                c"vkDestroyGpaSessionAMD",
            )?),
            cmd_begin_session: std::mem::transmute::<*const c_void, FnCmdBeginGpaSession>(load(
                c"vkCmdBeginGpaSessionAMD",
            )?),
            cmd_end_session: std::mem::transmute::<*const c_void, FnCmdBeginGpaSession>(load(
                c"vkCmdEndGpaSessionAMD",
            )?),
            cmd_begin_sample: std::mem::transmute::<*const c_void, FnCmdBeginGpaSample>(load(
                c"vkCmdBeginGpaSampleAMD",
            )?),
            cmd_end_sample: std::mem::transmute::<*const c_void, FnCmdEndGpaSample>(load(
                c"vkCmdEndGpaSampleAMD",
            )?),
            get_status: std::mem::transmute::<*const c_void, FnGetGpaSessionStatus>(load(
                c"vkGetGpaSessionStatusAMD",
            )?),
            get_results: std::mem::transmute::<*const c_void, FnGetGpaSessionResults>(load(
                c"vkGetGpaSessionResultsAMD",
            )?),
            reset_session: std::mem::transmute::<*const c_void, FnResetGpaSession>(load(
                c"vkResetGpaSessionAMD",
            )?),
        })
    }
}

fn run() -> Result<(), String> {
    let mode = std::env::var("LAMPAS_PROBE_MODE").unwrap_or_default();
    let cooperative = mode == "cooperative";
    let performance_query_mode = mode == "performance-query";
    let shader_clock_mode = mode == "shader-clock";
    let cooperative_vector_mode = mode == "cooperative-vector";
    let robustness2_mode = mode == "robustness2";
    let untyped_pointers_mode = mode == "untyped-pointers";
    let trace_16bit_mode = mode == "trace-16bit";
    let long_vector_mode = mode == "long-vector";
    let push_bank_mode = mode == "push-bank";
    let window = Window::create()?;
    let entry = unsafe { ash::Entry::load() }.map_err(|error| format!("vulkan loader: {error}"))?;
    let application = vk::ApplicationInfo::default()
        .application_name(c"lampas-vk-trace-probe")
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
    let required_extension = match mode.as_str() {
        "gpa" => Some(c"VK_AMD_gpa_interface"),
        "performance-query" => Some(c"VK_KHR_performance_query"),
        "shader-clock" => Some(c"VK_KHR_shader_clock"),
        "cooperative-vector" => Some(c"VK_NV_cooperative_vector"),
        "robustness2" => Some(c"VK_EXT_robustness2"),
        "untyped-pointers" => Some(c"VK_KHR_shader_untyped_pointers"),
        "long-vector" => Some(c"VK_EXT_shader_long_vector"),
        "push-bank" => Some(c"VK_NV_push_constant_bank"),
        _ => None,
    };
    let found = find_physical(&instance, &surface_instance, surface, required_extension)?;
    let priorities = [1.0f32];
    let queue_create = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(found.queue_family)
        .queue_priorities(&priorities)];
    let properties = unsafe { instance.enumerate_device_extension_properties(found.physical) }
        .map_err(|error| format!("device extensions: {error}"))?;
    let has_extension = |name: &std::ffi::CStr| {
        properties
            .iter()
            .any(|property| property.extension_name_as_c_str() == Ok(name))
    };
    let split_barrier_available = has_extension(c"VK_EXT_shader_split_barrier");
    let constant_data_available = has_extension(c"VK_KHR_shader_constant_data");
    let device_fault_available = has_extension(c"VK_KHR_device_fault");
    let shader_abort_available =
        has_extension(c"VK_KHR_shader_abort") && device_fault_available && constant_data_available;
    let bfloat16_available = has_extension(c"VK_KHR_shader_bfloat16");
    let float8_available = has_extension(c"VK_EXT_shader_float8");
    let ocp_available = has_extension(c"VK_EXT_shader_ocp_microscaling_types");
    let replicated_available = has_extension(c"VK_EXT_shader_replicated_composites");
    let fma_available = has_extension(c"VK_KHR_shader_fma");
    let index64_available = has_extension(c"VK_EXT_shader_64bit_indexing");
    let raw_access_available = has_extension(c"VK_NV_raw_access_chains");
    let cooperative_matrix_available = has_extension(c"VK_KHR_cooperative_matrix");
    let cooperative_maintenance_available =
        has_extension(c"VK_EXT_cooperative_matrix_maintenance1");
    let cooperative2_available = has_extension(c"VK_NV_cooperative_matrix2");
    let decode_vector_available = has_extension(c"VK_NV_cooperative_matrix_decode_vector");
    let cooperative_layouts_available = has_extension(c"VK_ARM_cooperative_matrix_layouts");
    let gpa_available = has_extension(c"VK_AMD_gpa_interface");
    let performance_query_available = has_extension(c"VK_KHR_performance_query");
    let shader_clock_available = has_extension(c"VK_KHR_shader_clock");
    let cooperative_vector_available = has_extension(c"VK_NV_cooperative_vector");
    let robustness2_available = has_extension(c"VK_EXT_robustness2");
    let untyped_pointers_available = has_extension(c"VK_KHR_shader_untyped_pointers");
    let long_vector_available = has_extension(c"VK_EXT_shader_long_vector");
    let push_bank_available = has_extension(c"VK_NV_push_constant_bank");
    let maintenance6_available = has_extension(c"VK_KHR_maintenance6");
    let mut split_barrier = FeatureBlock::<1> {
        s_type: 1_000_305_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut float16_int8 = FeatureBlock::<2> {
        s_type: 1_000_082_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 2],
    };
    let mut constant_data = FeatureBlock::<1> {
        s_type: 1_000_231_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut shader_abort = FeatureBlock::<1> {
        s_type: 1_000_233_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut device_fault = FeatureBlock::<2> {
        s_type: 1_000_573_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 2],
    };
    let mut bfloat16 = FeatureBlock::<3> {
        s_type: 1_000_141_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 3],
    };
    let mut float8 = FeatureBlock::<2> {
        s_type: 1_000_567_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 2],
    };
    let mut ocp = FeatureBlock::<4> {
        s_type: 1_000_672_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 4],
    };
    let mut replicated = FeatureBlock::<1> {
        s_type: 1_000_564_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut fma = FeatureBlock::<3> {
        s_type: 1_000_579_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 3],
    };
    let mut index64 = FeatureBlock::<1> {
        s_type: 1_000_627_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut raw_access = FeatureBlock::<1> {
        s_type: 1_000_555_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut cooperative_matrix = FeatureBlock::<2> {
        s_type: 1_000_506_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 2],
    };
    let mut cooperative_maintenance = FeatureBlock::<5> {
        s_type: 1_000_659_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 5],
    };
    let mut cooperative2 = FeatureBlock::<7> {
        s_type: 1_000_593_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 7],
    };
    let mut decode_vector = FeatureBlock::<1> {
        s_type: 1_000_689_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut cooperative_layouts = FeatureBlock::<1> {
        s_type: 1_000_670_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut ycbcr_conversion = FeatureBlock::<1> {
        s_type: 1_000_156_004,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut memory_model = FeatureBlock::<3> {
        s_type: 1_000_211_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 3],
    };
    let mut gpa_features = FeatureBlock::<4> {
        s_type: 1_000_133_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 4],
    };
    let mut performance_query = FeatureBlock::<2> {
        s_type: 1_000_116_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 2],
    };
    let mut shader_clock = FeatureBlock::<2> {
        s_type: 1_000_181_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 2],
    };
    let mut cooperative_vector = FeatureBlock::<2> {
        s_type: 1_000_491_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 2],
    };
    let mut robustness2 = FeatureBlock::<3> {
        s_type: 1_000_286_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 3],
    };
    let mut untyped_pointers = FeatureBlock::<1> {
        s_type: 1_000_387_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut long_vector = FeatureBlock::<1> {
        s_type: 1_000_635_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut push_bank = FeatureBlock::<1> {
        s_type: 1_000_580_001,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut maintenance6 = FeatureBlock::<1> {
        s_type: 1_000_545_000,
        p_next: std::ptr::null_mut(),
        flags: [0],
    };
    let mut buffer_device_address = FeatureBlock::<3> {
        s_type: 1_000_257_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 3],
    };
    let mut storage16 = FeatureBlock::<4> {
        s_type: 1_000_083_000,
        p_next: std::ptr::null_mut(),
        flags: [0; 4],
    };
    let mut query_tail: *mut std::ffi::c_void = std::ptr::null_mut();
    query_tail = buffer_device_address.link(query_tail);
    query_tail = storage16.link(query_tail);
    query_tail = float16_int8.link(query_tail);
    query_tail = ycbcr_conversion.link(query_tail);
    query_tail = memory_model.link(query_tail);
    if gpa_available {
        query_tail = gpa_features.link(query_tail);
    }
    if split_barrier_available {
        query_tail = split_barrier.link(query_tail);
    }
    if constant_data_available {
        query_tail = constant_data.link(query_tail);
    }
    if shader_abort_available {
        query_tail = shader_abort.link(query_tail);
    }
    if device_fault_available {
        query_tail = device_fault.link(query_tail);
    }
    if bfloat16_available {
        query_tail = bfloat16.link(query_tail);
    }
    if float8_available {
        query_tail = float8.link(query_tail);
    }
    if ocp_available {
        query_tail = ocp.link(query_tail);
    }
    if replicated_available {
        query_tail = replicated.link(query_tail);
    }
    if fma_available {
        query_tail = fma.link(query_tail);
    }
    if index64_available {
        query_tail = index64.link(query_tail);
    }
    if raw_access_available {
        query_tail = raw_access.link(query_tail);
    }
    if cooperative_matrix_available {
        query_tail = cooperative_matrix.link(query_tail);
    }
    if cooperative_maintenance_available {
        query_tail = cooperative_maintenance.link(query_tail);
    }
    if cooperative2_available {
        query_tail = cooperative2.link(query_tail);
    }
    if decode_vector_available {
        query_tail = decode_vector.link(query_tail);
    }
    if cooperative_layouts_available {
        query_tail = cooperative_layouts.link(query_tail);
    }
    if performance_query_mode && performance_query_available {
        query_tail = performance_query.link(query_tail);
    }
    if shader_clock_available {
        query_tail = shader_clock.link(query_tail);
    }
    if cooperative_vector_available {
        query_tail = cooperative_vector.link(query_tail);
    }
    if robustness2_available {
        query_tail = robustness2.link(query_tail);
    }
    if untyped_pointers_available {
        query_tail = untyped_pointers.link(query_tail);
    }
    if long_vector_available {
        query_tail = long_vector.link(query_tail);
    }
    if push_bank_available {
        query_tail = push_bank.link(query_tail);
    }
    if maintenance6_available {
        query_tail = maintenance6.link(query_tail);
    }
    let mut features2 = vk::PhysicalDeviceFeatures2 {
        p_next: query_tail,
        ..Default::default()
    };
    unsafe { instance.get_physical_device_features2(found.physical, &mut features2) };
    let split_barrier_enabled = split_barrier_available && split_barrier.flags[0] != 0;
    let constant_data_enabled = constant_data_available && constant_data.flags[0] != 0;
    let shader_abort_enabled = shader_abort_available && shader_abort.flags[0] != 0;
    let ycbcr_conversion_enabled = ycbcr_conversion.flags[0] != 0;
    let cooperative_layouts_enabled =
        cooperative_layouts_available && cooperative_layouts.flags[0] != 0;
    let gpa_mode = mode == "gpa";
    let spirv_types = mode == "spirv-types";
    let extensions_mode = mode == "extensions";
    let cooperative_layouts_mode = mode == "cooperative-layouts";
    let ycbcr_mode = mode == "ycbcr";
    if performance_query_mode && (!performance_query_available || performance_query.flags[0] == 0) {
        return Err(
            "trace unsupported: missing VK_KHR_performance_query performanceCounterQueryPools feature"
                .to_owned(),
        );
    }
    if shader_clock_mode
        && (!shader_clock_available || shader_clock.flags.iter().all(|flag| *flag == 0))
    {
        return Err(
            "trace unsupported: missing VK_KHR_shader_clock shaderSubgroupClock or shaderDeviceClock"
                .to_owned(),
        );
    }
    if cooperative_vector_mode
        && (!cooperative_vector_available || cooperative_vector.flags[0] == 0)
    {
        return Err(
            "trace unsupported: missing VK_NV_cooperative_vector cooperativeVector feature"
                .to_owned(),
        );
    }
    if robustness2_mode
        && (!robustness2_available || robustness2.flags[0] == 0 || robustness2.flags[2] == 0)
    {
        return Err(
            "trace unsupported: missing VK_EXT_robustness2 robustBufferAccess2 or nullDescriptor feature"
                .to_owned(),
        );
    }
    if untyped_pointers_mode && (!untyped_pointers_available || untyped_pointers.flags[0] == 0) {
        return Err(
            "trace unsupported: missing VK_KHR_shader_untyped_pointers shaderUntypedPointers feature"
                .to_owned(),
        );
    }
    if trace_16bit_mode && (float16_int8.flags[0] == 0 || features2.features.shader_int16 == 0) {
        return Err("trace unsupported: missing shaderFloat16 or shaderInt16 feature".to_owned());
    }
    #[repr(C)]
    struct LongVectorPropertiesRaw {
        s_type: i32,
        p_next: *mut c_void,
        max_vector_components: u32,
    }
    let mut long_vector_properties = LongVectorPropertiesRaw {
        s_type: 1_000_635_001,
        p_next: std::ptr::null_mut(),
        max_vector_components: 0,
    };
    if long_vector_mode {
        if !long_vector_available || long_vector.flags[0] == 0 {
            return Err(
                "trace unsupported: missing VK_EXT_shader_long_vector longVector feature"
                    .to_owned(),
            );
        }
        let mut properties = vk::PhysicalDeviceProperties2 {
            p_next: (&mut long_vector_properties as *mut LongVectorPropertiesRaw).cast(),
            ..Default::default()
        };
        unsafe {
            instance.get_physical_device_properties2(found.physical, &mut properties);
        }
        if long_vector_properties.max_vector_components < 8 {
            return Err(format!(
                "trace unsupported: VK_EXT_shader_long_vector maxVectorComponents {} is below 8",
                long_vector_properties.max_vector_components
            ));
        }
    }
    if push_bank_mode
        && (!push_bank_available
            || !maintenance6_available
            || push_bank.flags[0] == 0
            || maintenance6.flags[0] == 0)
    {
        return Err(
            "trace unsupported: missing VK_NV_push_constant_bank pushConstantBank or VK_KHR_maintenance6 feature".to_owned(),
        );
    }
    #[repr(C)]
    struct PushBankPropertiesRaw {
        s_type: i32,
        p_next: *mut c_void,
        max_graphics_push_constant_banks: u32,
        max_compute_push_constant_banks: u32,
        max_graphics_push_data_banks: u32,
        max_compute_push_data_banks: u32,
    }
    if push_bank_mode {
        let mut push_properties = PushBankPropertiesRaw {
            s_type: 1_000_580_002,
            p_next: std::ptr::null_mut(),
            max_graphics_push_constant_banks: 0,
            max_compute_push_constant_banks: 0,
            max_graphics_push_data_banks: 0,
            max_compute_push_data_banks: 0,
        };
        let mut properties = vk::PhysicalDeviceProperties2 {
            p_next: (&mut push_properties as *mut PushBankPropertiesRaw).cast(),
            ..Default::default()
        };
        unsafe {
            instance.get_physical_device_properties2(found.physical, &mut properties);
        }
        if push_properties.max_compute_push_constant_banks < 2 {
            return Err(format!(
                "trace unsupported: VK_NV_push_constant_bank exposes {} compute push constant banks",
                push_properties.max_compute_push_constant_banks
            ));
        }
    }
    if gpa_mode && (!gpa_available || gpa_features.flags[0] == 0) {
        return Err(
            "trace unsupported: missing VK_AMD_gpa_interface perfCounters feature".to_owned(),
        );
    }
    if extensions_mode && float16_int8.flags[1] == 0 {
        return Err(
            "trace unsupported: missing VkPhysicalDeviceShaderFloat16Int8Features::shaderInt8"
                .to_owned(),
        );
    }
    if spirv_types {
        if float16_int8.flags[0] == 0 {
            return Err(
                "trace unsupported: missing VkPhysicalDeviceShaderFloat16Int8Features::shaderFloat16"
                    .to_owned(),
            );
        }
        if features2.features.shader_int64 == 0 {
            return Err(
                "trace unsupported: missing VkPhysicalDeviceFeatures::shaderInt64".to_owned(),
            );
        }
    }
    if ycbcr_mode && !ycbcr_conversion_enabled {
        return Err(
            "trace unsupported: missing VkPhysicalDeviceSamplerYcbcrConversionFeatures::samplerYcbcrConversion"
                .to_owned(),
        );
    }
    if cooperative {
        let missing = [
            (
                memory_model.flags[0] == 0,
                "VkPhysicalDeviceVulkanMemoryModelFeatures::vulkanMemoryModel",
            ),
            (
                !cooperative_matrix_available || cooperative_matrix.flags[0] == 0,
                "VK_KHR_cooperative_matrix cooperativeMatrix",
            ),
            (
                !cooperative_maintenance_available
                    || cooperative_maintenance.flags[1..].contains(&0),
                "VK_EXT_cooperative_matrix_maintenance1 features",
            ),
            (
                !cooperative2_available
                    || [3usize, 5, 6]
                        .iter()
                        .any(|index| cooperative2.flags[*index] == 0),
                "VK_NV_cooperative_matrix2 features",
            ),
            (
                !decode_vector_available || decode_vector.flags[0] == 0,
                "VK_NV_cooperative_matrix_decode_vector feature",
            ),
            (
                float16_int8.flags[0] == 0,
                "VkPhysicalDeviceShaderFloat16Int8Features::shaderFloat16",
            ),
            (
                buffer_device_address.flags[0] == 0,
                "VkPhysicalDeviceBufferDeviceAddressFeatures::bufferDeviceAddress",
            ),
            (
                storage16.flags[0] == 0,
                "VkPhysicalDevice16BitStorageFeatures::storageBuffer16BitAccess",
            ),
        ]
        .into_iter()
        .find_map(|(missing, name)| missing.then_some(name));
        if let Some(name) = missing {
            return Err(format!("trace unsupported: missing {name}"));
        }
    }
    if cooperative_layouts_mode
        && (!cooperative_matrix_available
            || cooperative_matrix.flags[0] == 0
            || memory_model.flags[0] == 0
            || !cooperative_layouts_enabled)
    {
        return Err(
            "trace unsupported: missing VK_ARM_cooperative_matrix_layouts cooperativeMatrixArmLayouts"
                .to_owned(),
        );
    }
    if spirv_types {
        let requirements = [
            (
                bfloat16_available && bfloat16.flags[0] != 0,
                "VK_KHR_shader_bfloat16 shaderBFloat16Type",
            ),
            (
                float8_available && float8.flags[0] != 0,
                "VK_EXT_shader_float8 shaderFloat8",
            ),
            (
                ocp_available && ocp.flags.iter().all(|value| *value != 0),
                "VK_EXT_shader_ocp_microscaling_types features",
            ),
            (
                replicated_available && replicated.flags[0] != 0,
                "VK_EXT_shader_replicated_composites shaderReplicatedComposites",
            ),
            (
                fma_available && fma.flags[1] != 0,
                "VK_KHR_shader_fma shaderFmaFloat32",
            ),
            (
                index64_available && index64.flags[0] != 0,
                "VK_EXT_shader_64bit_indexing shader64BitIndexing",
            ),
            (
                raw_access_available && raw_access.flags[0] != 0,
                "VK_NV_raw_access_chains shaderRawAccessChains",
            ),
        ];
        for (available, name) in requirements {
            if !available {
                return Err(format!("trace unsupported: missing {name}"));
            }
        }
    } else if extensions_mode && (!split_barrier_enabled || !constant_data_enabled) {
        return Err(
            "trace unsupported: missing VK_EXT_shader_split_barrier or VK_KHR_shader_constant_data features"
                .to_owned(),
        );
    }
    let cooperative_config = if cooperative {
        Some(select_cooperative_config(
            &entry,
            &instance,
            found.physical,
        )?)
    } else {
        None
    };
    let shader_words = if spirv_types {
        crate::vk_raw::spirv_types()
    } else if extensions_mode {
        crate::vk_raw::spirv_extensions()
    } else if cooperative {
        let config = cooperative_config.as_ref().ok_or_else(|| {
            "trace unsupported: missing cooperative matrix configuration".to_owned()
        })?;
        crate::vk_raw::spirv_cooperative(
            config.rows,
            config.columns,
            config.depth,
            config.subgroup_size,
        )
    } else if cooperative_layouts_mode {
        crate::vk_raw::spirv_cooperative_layouts()
    } else if shader_clock_mode {
        spirv::spirv("vk_clock")?
    } else if cooperative_vector_mode {
        spirv::spirv("vk_cooperative_vector")?
    } else if robustness2_mode {
        spirv::spirv("vk_robustness2")?
    } else if untyped_pointers_mode {
        crate::vk_raw::spirv_untyped_pointers()
    } else if trace_16bit_mode {
        spirv::spirv("vk_trace_16bit")?
    } else if long_vector_mode {
        crate::vk_raw::spirv_long_vector()
    } else if push_bank_mode {
        crate::vk_raw::spirv_push_bank()
    } else if gpa_mode || ycbcr_mode || performance_query_mode {
        spirv::spirv("vk_presentation")?
    } else {
        spirv::spirv("vk_trace_workgroup")?
    };
    let mut device_extensions = vec![ash::khr::swapchain::NAME.as_ptr()];
    let mut feature_tail: *mut std::ffi::c_void = std::ptr::null_mut();
    if cooperative {
        buffer_device_address.flags[1] = 0;
        buffer_device_address.flags[2] = 0;
        feature_tail = buffer_device_address.link(feature_tail);
        feature_tail = storage16.link(feature_tail);
    }
    feature_tail = float16_int8.link(feature_tail);
    feature_tail = memory_model.link(feature_tail);
    if ycbcr_conversion_enabled {
        feature_tail = ycbcr_conversion.link(feature_tail);
    }
    if split_barrier_available {
        feature_tail = split_barrier.link(feature_tail);
        device_extensions.push(c"VK_EXT_shader_split_barrier".as_ptr());
    }
    if constant_data_available {
        feature_tail = constant_data.link(feature_tail);
        device_extensions.push(c"VK_KHR_shader_constant_data".as_ptr());
    }
    if shader_abort_enabled {
        feature_tail = shader_abort.link(feature_tail);
    }
    if device_fault_available {
        feature_tail = device_fault.link(feature_tail);
        device_extensions.push(c"VK_KHR_device_fault".as_ptr());
    }
    if shader_abort_enabled {
        device_extensions.push(c"VK_KHR_shader_abort".as_ptr());
    }
    if bfloat16_available {
        feature_tail = bfloat16.link(feature_tail);
        device_extensions.push(c"VK_KHR_shader_bfloat16".as_ptr());
    }
    if float8_available {
        feature_tail = float8.link(feature_tail);
        device_extensions.push(c"VK_EXT_shader_float8".as_ptr());
    }
    if ocp_available {
        feature_tail = ocp.link(feature_tail);
        device_extensions.push(c"VK_EXT_shader_ocp_microscaling_types".as_ptr());
    }
    if replicated_available {
        feature_tail = replicated.link(feature_tail);
        device_extensions.push(c"VK_EXT_shader_replicated_composites".as_ptr());
    }
    if fma_available {
        feature_tail = fma.link(feature_tail);
        device_extensions.push(c"VK_KHR_shader_fma".as_ptr());
    }
    if index64_available {
        feature_tail = index64.link(feature_tail);
        device_extensions.push(c"VK_EXT_shader_64bit_indexing".as_ptr());
    }
    if raw_access_available {
        feature_tail = raw_access.link(feature_tail);
        device_extensions.push(c"VK_NV_raw_access_chains".as_ptr());
    }
    if cooperative_matrix_available {
        feature_tail = cooperative_matrix.link(feature_tail);
        device_extensions.push(c"VK_KHR_cooperative_matrix".as_ptr());
    }
    if cooperative_maintenance_available {
        feature_tail = cooperative_maintenance.link(feature_tail);
        device_extensions.push(c"VK_EXT_cooperative_matrix_maintenance1".as_ptr());
    }
    if cooperative2_available {
        feature_tail = cooperative2.link(feature_tail);
        device_extensions.push(c"VK_NV_cooperative_matrix2".as_ptr());
    }
    if decode_vector_available {
        feature_tail = decode_vector.link(feature_tail);
        device_extensions.push(c"VK_NV_cooperative_matrix_decode_vector".as_ptr());
    }
    if cooperative_layouts_available {
        feature_tail = cooperative_layouts.link(feature_tail);
        device_extensions.push(c"VK_ARM_cooperative_matrix_layouts".as_ptr());
    }
    if gpa_available {
        feature_tail = gpa_features.link(feature_tail);
        device_extensions.push(c"VK_AMD_gpa_interface".as_ptr());
    }
    if performance_query_mode {
        performance_query.flags[0] = 1;
        feature_tail = performance_query.link(feature_tail);
        device_extensions.push(c"VK_KHR_performance_query".as_ptr());
    }
    if shader_clock_mode {
        feature_tail = shader_clock.link(feature_tail);
        device_extensions.push(c"VK_KHR_shader_clock".as_ptr());
    }
    if cooperative_vector_mode {
        feature_tail = cooperative_vector.link(feature_tail);
        device_extensions.push(c"VK_NV_cooperative_vector".as_ptr());
    }
    if robustness2_mode {
        feature_tail = robustness2.link(feature_tail);
        device_extensions.push(c"VK_EXT_robustness2".as_ptr());
    }
    if untyped_pointers_mode {
        feature_tail = untyped_pointers.link(feature_tail);
        device_extensions.push(c"VK_KHR_shader_untyped_pointers".as_ptr());
    }
    if long_vector_mode {
        feature_tail = long_vector.link(feature_tail);
        device_extensions.push(c"VK_EXT_shader_long_vector".as_ptr());
    }
    if push_bank_mode {
        feature_tail = maintenance6.link(feature_tail);
        feature_tail = push_bank.link(feature_tail);
        device_extensions.push(c"VK_KHR_maintenance6".as_ptr());
        device_extensions.push(c"VK_NV_push_constant_bank".as_ptr());
    }
    let device_create = vk::DeviceCreateInfo {
        p_next: feature_tail,
        ..Default::default()
    }
    .enabled_features(&features2.features)
    .queue_create_infos(&queue_create)
    .enabled_extension_names(&device_extensions);
    let device = unsafe { instance.create_device(found.physical, &device_create, None) }
        .map_err(|error| format!("vkCreateDevice: {error}"))?;
    let queue = unsafe { device.get_device_queue(found.queue_family, 0) };
    let maintenance6_device = if push_bank_mode {
        Some(ash::khr::maintenance6::Device::new(&instance, &device))
    } else {
        None
    };
    let gpa = if gpa_mode {
        let api = load_gpa(&instance, device.handle())?;
        let create_info = GpaSessionCreateInfo {
            s_type: 1_000_133_003,
            p_next: std::ptr::null(),
            secondary_copy_source: 0,
        };
        let mut session = 0u64;
        let result = unsafe {
            (api.create_session)(
                device.handle(),
                &create_info,
                std::ptr::null(),
                &mut session,
            )
        };
        if result != vk::Result::SUCCESS || session == 0 {
            return Err(format!("vkCreateGpaSessionAMD: {result:?}"));
        }
        Some((api, session))
    } else {
        None
    };
    let performance = if performance_query_mode {
        let loader = ash::khr::performance_query::Instance::new(&entry, &instance);
        let device_loader = ash::khr::performance_query::Device::new(&instance, &device);
        let counter_count = unsafe {
            loader.enumerate_physical_device_queue_family_performance_query_counters_len(
                found.physical,
                found.queue_family,
            )
        }
        .map_err(|error| format!("performance query counters: {error}"))?;
        if counter_count == 0 {
            return Err(
                "trace unsupported: queue family exposes no performance counters".to_owned(),
            );
        }
        let mut counters = vec![vk::PerformanceCounterKHR::default(); counter_count];
        let mut descriptions = vec![vk::PerformanceCounterDescriptionKHR::default(); counter_count];
        unsafe {
            loader.enumerate_physical_device_queue_family_performance_query_counters(
                found.physical,
                found.queue_family,
                &mut counters,
                &mut descriptions,
            )
        }
        .map_err(|error| format!("performance query counters: {error}"))?;
        let selected = counters
            .iter()
            .position(|counter| counter.scope == vk::PerformanceCounterScopeKHR::COMMAND)
            .or_else(|| {
                counters.iter().position(|counter| {
                    counter.scope == vk::PerformanceCounterScopeKHR::RENDER_PASS
                })
            })
            .ok_or_else(|| {
                "trace unsupported: no command or render pass scoped performance counter available"
                    .to_owned()
            })?;
        let indices = [selected as u32];
        let mut perf_info = vk::QueryPoolPerformanceCreateInfoKHR::default()
            .queue_family_index(found.queue_family)
            .counter_indices(&indices);
        let passes = unsafe {
            loader.get_physical_device_queue_family_performance_query_passes(
                found.physical,
                &perf_info,
            )
        };
        if passes == 0 {
            return Err("trace unsupported: performance query passes are zero".to_owned());
        }
        let pool_create = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::PERFORMANCE_QUERY_KHR)
            .query_count(1)
            .push_next(&mut perf_info);
        let query_pool = unsafe { device.create_query_pool(&pool_create, None) }
            .map_err(|error| format!("performance query pool: {error}"))?;
        let lock = vk::AcquireProfilingLockInfoKHR::default()
            .flags(vk::AcquireProfilingLockFlagsKHR::empty())
            .timeout(5_000_000_000);
        unsafe { device_loader.acquire_profiling_lock(&lock) }
            .map_err(|error| format!("vkAcquireProfilingLockKHR: {error}"))?;
        let fence = unsafe { device.create_fence(&vk::FenceCreateInfo::default(), None) }
            .map_err(|error| format!("performance query fence: {error}"))?;
        Some((device_loader, query_pool, passes, fence))
    } else {
        None
    };
    let mem_properties = unsafe { instance.get_physical_device_memory_properties(found.physical) };
    let _ycbcr_resources = if ycbcr_mode {
        let format = vk::Format::G8_B8R8_2PLANE_420_UNORM;
        let format_properties =
            unsafe { instance.get_physical_device_format_properties(found.physical, format) };
        if !format_properties
            .optimal_tiling_features
            .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE | vk::FormatFeatureFlags::TRANSFER_SRC)
        {
            return Err(
                "trace unsupported: YCbCr 420 format lacks optimal tiling sampled or transfer support"
                    .to_owned(),
            );
        }
        let conversion_create = vk::SamplerYcbcrConversionCreateInfo::default()
            .format(format)
            .ycbcr_model(vk::SamplerYcbcrModelConversion::YCBCR_601)
            .ycbcr_range(vk::SamplerYcbcrRange::ITU_FULL);
        let conversion =
            unsafe { device.create_sampler_ycbcr_conversion(&conversion_create, None) }
                .map_err(|error| format!("ycbcr conversion: {error}"))?;
        let image_create = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width: 32,
                height: 32,
                depth: 1,
            })
            .mip_levels(2)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_SRC)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let image = unsafe { device.create_image(&image_create, None) }
            .map_err(|error| format!("ycbcr image: {error}"))?;
        let requirements = unsafe { device.get_image_memory_requirements(image) };
        let memory_type = (0..mem_properties.memory_type_count)
            .find(|index| {
                requirements.memory_type_bits & (1 << index) != 0
                    && mem_properties.memory_types[*index as usize]
                        .property_flags
                        .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
            })
            .or_else(|| {
                (0..mem_properties.memory_type_count)
                    .find(|index| requirements.memory_type_bits & (1 << index) != 0)
            })
            .ok_or_else(|| "trace unsupported: no memory type for the ycbcr image".to_owned())?;
        let memory = unsafe {
            device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(memory_type),
                None,
            )
        }
        .map_err(|error| format!("ycbcr image memory: {error}"))?;
        unsafe { device.bind_image_memory(image, memory, 0) }
            .map_err(|error| format!("bind ycbcr image memory: {error}"))?;
        let mut conversion_info = vk::SamplerYcbcrConversionInfo::default().conversion(conversion);
        let view_create = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(format)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 2,
                base_array_layer: 0,
                layer_count: 1,
            })
            .push_next(&mut conversion_info);
        let view = unsafe { device.create_image_view(&view_create, None) }
            .map_err(|error| format!("ycbcr image view: {error}"))?;
        Some((conversion, image, memory, view))
    } else {
        None
    };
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
    let shader_module = unsafe {
        device.create_shader_module(
            &vk::ShaderModuleCreateInfo::default().code(&shader_words),
            None,
        )
    }
    .map_err(|error| format!("shader module: {error}"))?;
    let shader_bindings = [
        vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::COMPUTE),
        vk::DescriptorSetLayoutBinding::default()
            .binding(1)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::COMPUTE),
    ];
    let descriptor_layout = unsafe {
        device.create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default().bindings(if robustness2_mode {
                &shader_bindings[..]
            } else {
                &shader_bindings[..1]
            }),
            None,
        )
    }
    .map_err(|error| format!("descriptor set layout: {error}"))?;
    let push_constant_range = [vk::PushConstantRange::default()
        .stage_flags(vk::ShaderStageFlags::COMPUTE)
        .offset(0)
        .size(8)];
    let compute_layout = unsafe {
        device.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo::default()
                .set_layouts(std::slice::from_ref(&descriptor_layout))
                .push_constant_ranges(if push_bank_mode {
                    &push_constant_range[..]
                } else {
                    &[]
                }),
            None,
        )
    }
    .map_err(|error| format!("pipeline layout: {error}"))?;
    let compute_pipeline = unsafe {
        device.create_compute_pipelines(
            vk::PipelineCache::null(),
            &[vk::ComputePipelineCreateInfo::default()
                .stage(
                    vk::PipelineShaderStageCreateInfo::default()
                        .stage(vk::ShaderStageFlags::COMPUTE)
                        .module(shader_module)
                        .name(c"main"),
                )
                .layout(compute_layout)],
            None,
        )
    }
    .map_err(|(_, error)| format!("compute pipeline: {error}"))?
    .into_iter()
    .next()
    .ok_or_else(|| "compute pipeline list is empty".to_owned())?;
    let buffer_size = cooperative_config.as_ref().map_or(128u64, |config| {
        let elements = u64::from(config.rows) * u64::from(config.depth)
            + u64::from(config.depth) * u64::from(config.columns)
            + u64::from(config.rows) * u64::from(config.columns)
            + u64::from(config.rows) * u64::from(config.depth)
            + 8;
        (elements * 2).div_ceil(256) * 256
    });
    let output_buffer = unsafe {
        device.create_buffer(
            &vk::BufferCreateInfo::default()
                .size(buffer_size)
                .usage(
                    vk::BufferUsageFlags::STORAGE_BUFFER
                        | if cooperative {
                            vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                        } else {
                            vk::BufferUsageFlags::empty()
                        },
                )
                .sharing_mode(vk::SharingMode::EXCLUSIVE),
            None,
        )
    }
    .map_err(|error| format!("output buffer: {error}"))?;
    let output_requirements = unsafe { device.get_buffer_memory_requirements(output_buffer) };
    let output_memory_type = (0..mem_properties.memory_type_count)
        .find(|index| {
            output_requirements.memory_type_bits & (1 << index) != 0
                && mem_properties.memory_types[*index as usize]
                    .property_flags
                    .contains(
                        vk::MemoryPropertyFlags::HOST_VISIBLE
                            | vk::MemoryPropertyFlags::HOST_COHERENT,
                    )
        })
        .ok_or_else(|| {
            "trace unsupported: no host visible memory for the output buffer".to_owned()
        })?;
    let output_memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(output_requirements.size)
                .memory_type_index(output_memory_type),
            None,
        )
    }
    .map_err(|error| format!("output memory: {error}"))?;
    unsafe { device.bind_buffer_memory(output_buffer, output_memory, 0) }
        .map_err(|error| format!("bind output buffer: {error}"))?;
    let output_pointer =
        unsafe { device.map_memory(output_memory, 0, buffer_size, vk::MemoryMapFlags::empty()) }
            .map_err(|error| format!("map output memory: {error}"))?;
    let byte_count = usize::try_from(buffer_size)
        .map_err(|_| format!("output buffer size {buffer_size} exceeds usize"))?;
    unsafe {
        std::ptr::write_bytes(output_pointer.cast::<u8>(), 0, byte_count);
        if cooperative {
            let bytes = std::slice::from_raw_parts_mut(output_pointer.cast::<u8>(), byte_count);
            let one = 0x3c00u16.to_le_bytes();
            for chunk in bytes.as_chunks_mut::<2>().0 {
                *chunk = one;
            }
        }
        device.unmap_memory(output_memory);
    }
    let descriptor_pool = unsafe {
        device.create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo::default()
                .max_sets(1)
                .pool_sizes(&[vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::STORAGE_BUFFER,
                    descriptor_count: if robustness2_mode { 2 } else { 1 },
                }]),
            None,
        )
    }
    .map_err(|error| format!("descriptor pool: {error}"))?;
    let descriptor_sets = unsafe {
        device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(descriptor_pool)
                .set_layouts(std::slice::from_ref(&descriptor_layout)),
        )
    }
    .map_err(|error| format!("descriptor set: {error}"))?;
    let descriptor_set = descriptor_sets[0];
    let buffer_info = [vk::DescriptorBufferInfo::default()
        .buffer(output_buffer)
        .offset(0)
        .range(buffer_size)];
    let null_buffer_info = [vk::DescriptorBufferInfo::default()
        .buffer(vk::Buffer::null())
        .offset(0)
        .range(vk::WHOLE_SIZE)];
    let writes = [
        vk::WriteDescriptorSet::default()
            .dst_set(descriptor_set)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .buffer_info(&buffer_info),
        vk::WriteDescriptorSet::default()
            .dst_set(descriptor_set)
            .dst_binding(1)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .buffer_info(&null_buffer_info),
    ];
    unsafe {
        device.update_descriptor_sets(
            if robustness2_mode {
                &writes[..]
            } else {
                &writes[..1]
            },
            &[],
        )
    };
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
            let usage = if performance_query_mode {
                vk::CommandBufferUsageFlags::empty()
            } else {
                vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT
            };
            device
                .begin_command_buffer(
                    command_buffer,
                    &vk::CommandBufferBeginInfo::default().flags(usage),
                )
                .map_err(|error| format!("begin command buffer: {error}"))?;
            if let Some((_, query_pool, _, _)) = &performance {
                device.cmd_reset_query_pool(command_buffer, *query_pool, 0, 1);
                device.cmd_begin_query(
                    command_buffer,
                    *query_pool,
                    0,
                    vk::QueryControlFlags::empty(),
                );
            }
            let mut gpa_sample_id = 0u32;
            if let Some((api, session)) = &gpa {
                let result = (api.cmd_begin_session)(command_buffer, *session);
                if result != vk::Result::SUCCESS {
                    return Err(format!("vkCmdBeginGpaSessionAMD: {result:?}"));
                }
                let counter = GpaPerfCounter {
                    block_type: 22,
                    block_instance: 0,
                    event_id: 0,
                };
                let sample_info = GpaSampleBeginInfo {
                    s_type: 1_000_133_002,
                    p_next: std::ptr::null(),
                    sample_type: 0,
                    sample_internal_operations: 0,
                    cache_flush_on_counter_collection: 1,
                    sq_shader_mask_enable: 0,
                    sq_shader_mask: 0,
                    perf_counter_count: 1,
                    p_perf_counters: &counter,
                    streaming_perf_trace_sample_interval: 0,
                    perf_counter_device_memory_limit: 0,
                    sq_thread_trace_enable: 0,
                    sq_thread_trace_suppress_instruction_tokens: 0,
                    sq_thread_trace_device_memory_limit: 0,
                    timing_pre_sample: 0,
                    timing_post_sample: 0,
                };
                let result = (api.cmd_begin_sample)(
                    command_buffer,
                    *session,
                    &sample_info,
                    &mut gpa_sample_id,
                );
                if result != vk::Result::SUCCESS {
                    return Err(format!("vkCmdBeginGpaSampleAMD: {result:?}"));
                }
            }
            device.cmd_bind_pipeline(
                command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                compute_pipeline,
            );
            device.cmd_bind_descriptor_sets(
                command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                compute_layout,
                0,
                std::slice::from_ref(&descriptor_set),
                &[],
            );
            if let Some(maintenance6_device) = &maintenance6_device {
                let push_values: [u32; 2] = [3, 4];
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
                    .layout(compute_layout)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
                    .offset(0)
                    .values(push_bytes);
                push_info.p_next = (&bank_info as *const PushConstantBankInfoRaw).cast();
                maintenance6_device.cmd_push_constants2(command_buffer, &push_info);
            }
            device.cmd_dispatch(command_buffer, if cooperative { 1 } else { 2 }, 1, 1);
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
            if let Some((_, query_pool, _, _)) = &performance {
                device.cmd_end_query(command_buffer, *query_pool, 0);
            }
            if let Some((api, session)) = &gpa {
                (api.cmd_end_sample)(command_buffer, *session, gpa_sample_id);
                let result = (api.cmd_end_session)(command_buffer, *session);
                if result != vk::Result::SUCCESS {
                    return Err(format!("vkCmdEndGpaSessionAMD: {result:?}"));
                }
            }
            device
                .end_command_buffer(command_buffer)
                .map_err(|error| format!("end command buffer: {error}"))?;
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            if let Some((_, query_pool, passes, fence)) = &performance {
                for pass in 0..*passes {
                    device
                        .reset_fences(std::slice::from_ref(fence))
                        .map_err(|error| format!("reset performance query fence: {error}"))?;
                    let mut pass_info =
                        vk::PerformanceQuerySubmitInfoKHR::default().counter_pass_index(pass);
                    let mut submit = vk::SubmitInfo::default()
                        .command_buffers(std::slice::from_ref(&command_buffer))
                        .push_next(&mut pass_info);
                    if pass == 0 {
                        submit = submit
                            .wait_semaphores(std::slice::from_ref(&acquire_semaphore))
                            .wait_dst_stage_mask(&wait_stages)
                            .signal_semaphores(std::slice::from_ref(&render_semaphore));
                    }
                    device
                        .queue_submit(queue, &[submit], *fence)
                        .map_err(|error| format!("submit performance query pass: {error}"))?;
                    device
                        .wait_for_fences(std::slice::from_ref(fence), true, u64::MAX)
                        .map_err(|error| format!("wait performance query fence: {error}"))?;
                }
                let mut results = [0u64; 1];
                let read = device.fp_v1_0().get_query_pool_results;
                let status = read(
                    device.handle(),
                    *query_pool,
                    0,
                    1,
                    std::mem::size_of_val(&results),
                    results.as_mut_ptr().cast(),
                    std::mem::size_of_val(&results) as u64,
                    vk::QueryResultFlags::empty(),
                );
                if status != vk::Result::SUCCESS {
                    return Err(format!("performance query results: {status:?}"));
                }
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
            if let Some((api, session)) = &gpa {
                device
                    .queue_wait_idle(queue)
                    .map_err(|error| format!("queue idle: {error}"))?;
                let mut polls = 0u32;
                loop {
                    let status = (api.get_status)(device.handle(), *session);
                    if status == vk::Result::SUCCESS {
                        break;
                    }
                    if status != vk::Result::NOT_READY || polls >= 10_000 {
                        return Err(format!("vkGetGpaSessionStatusAMD: {status:?}"));
                    }
                    polls += 1;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                let mut size = 0usize;
                let result = (api.get_results)(
                    device.handle(),
                    *session,
                    gpa_sample_id,
                    &mut size,
                    std::ptr::null_mut(),
                );
                if result != vk::Result::SUCCESS {
                    return Err(format!("vkGetGpaSessionResultsAMD size: {result:?}"));
                }
                let mut data = vec![0u8; size];
                if size != 0 {
                    let result = (api.get_results)(
                        device.handle(),
                        *session,
                        gpa_sample_id,
                        &mut size,
                        data.as_mut_ptr().cast(),
                    );
                    if result != vk::Result::SUCCESS {
                        return Err(format!("vkGetGpaSessionResultsAMD data: {result:?}"));
                    }
                }
                let result = (api.reset_session)(device.handle(), *session);
                if result != vk::Result::SUCCESS {
                    return Err(format!("vkResetGpaSessionAMD: {result:?}"));
                }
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
        }
        frames += 1;
        std::thread::sleep(std::time::Duration::from_millis(20));
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        if let Some((api, session)) = &gpa {
            (api.destroy_session)(device.handle(), *session, std::ptr::null());
        }
        device.device_wait_idle().ok();
        if let Some((loader, query_pool, _, fence)) = &performance {
            loader.release_profiling_lock();
            device.destroy_fence(*fence, None);
            device.destroy_query_pool(*query_pool, None);
        }
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
