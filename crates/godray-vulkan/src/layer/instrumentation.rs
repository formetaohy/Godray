use ash::vk;
use godray_core::ObjectKind;
use godray_model::Record;
use godray_model::vulkan::Object;
use godray_model::vulkan::instrumentation::{
    ShaderInstrumentation, ShaderInstrumentationCreateInfoArm, ShaderInstrumentationMetric,
    ShaderInstrumentationMetricBlock, ShaderInstrumentationMetricDescriptionArm,
    ShaderInstrumentationValues, decode_blocks,
};

use crate::layer::state::{self, ResourceEntry};

pub fn fetch_metrics(physical_device: vk::PhysicalDevice) -> Vec<ShaderInstrumentationMetric> {
    if let Some(data) = state::physical_device_data(physical_device)
        && !data.shader_instrumentation_metrics.is_empty()
    {
        return data.shader_instrumentation_metrics;
    }
    let Some(instance) = state::instance_for_physical_device(physical_device) else {
        return Vec::new();
    };
    let Some(next) = state::instance_next(instance) else {
        return Vec::new();
    };
    let Some(call) = next.enumerate_physical_device_shader_instrumentation_metrics_arm else {
        return Vec::new();
    };
    let mut count = 0u32;
    let result = unsafe { call(physical_device, &mut count, std::ptr::null_mut()) };
    if result != vk::Result::SUCCESS || count == 0 {
        return Vec::new();
    }
    let mut descriptions =
        vec![ShaderInstrumentationMetricDescriptionArm::default(); count as usize];
    let result = unsafe { call(physical_device, &mut count, descriptions.as_mut_ptr()) };
    if result != vk::Result::SUCCESS {
        return Vec::new();
    }
    descriptions.truncate(count as usize);
    let metrics = descriptions
        .iter()
        .map(|entry| ShaderInstrumentationMetric {
            name: godray_model::vulkan::instrumentation::description(&entry.name),
            description: godray_model::vulkan::instrumentation::description(&entry.description),
        })
        .collect::<Vec<_>>();
    state::record_shader_instrumentation_metrics(physical_device, metrics.clone());
    metrics
}

pub unsafe extern "system" fn enumerate_physical_device_shader_instrumentation_metrics_arm(
    physical_device: vk::PhysicalDevice,
    count: *mut u32,
    descriptions: *mut ShaderInstrumentationMetricDescriptionArm,
) -> vk::Result {
    let Some(instance) = state::instance_for_physical_device(physical_device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(next) = state::instance_next(instance) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) = state::next_function(
        next.enumerate_physical_device_shader_instrumentation_metrics_arm,
        "vkEnumeratePhysicalDeviceShaderInstrumentationMetricsARM",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(physical_device, count, descriptions) };
    if result == vk::Result::SUCCESS
        && !count.is_null()
        && !descriptions.is_null()
        && unsafe { *count } != 0
        && state::tables().capturing()
    {
        let entries = unsafe { std::slice::from_raw_parts(descriptions, *count as usize) };
        let metrics = entries
            .iter()
            .map(|entry| ShaderInstrumentationMetric {
                name: godray_model::vulkan::instrumentation::description(&entry.name),
                description: godray_model::vulkan::instrumentation::description(&entry.description),
            })
            .collect::<Vec<_>>();
        state::record_shader_instrumentation_metrics(physical_device, metrics);
    }
    result
}

pub unsafe extern "system" fn create_shader_instrumentation_arm(
    device: vk::Device,
    create_info: *const ShaderInstrumentationCreateInfoArm,
    allocator: *const vk::AllocationCallbacks<'_>,
    instrumentation: *mut u64,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_shader_instrumentation_arm,
        "vkCreateShaderInstrumentationARM",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, instrumentation) };
    if result != vk::Result::SUCCESS
        || instrumentation.is_null()
        || create_info.is_null()
        || !state::tables().capturing()
    {
        return result;
    }
    let info = unsafe { &*create_info };
    if info.s_type
        != godray_model::vulkan::instrumentation::STRUCTURE_TYPE_SHADER_INSTRUMENTATION_CREATE_INFO_ARM
    {
        state::blocker_now(format!(
            "vkCreateShaderInstrumentationARM carried structure type {}, which godray does not model, so the instrumentation object cannot be replayed",
            info.s_type
        ));
    }
    if !info.p_next.is_null() {
        state::warning_now(
            "vkCreateShaderInstrumentationARM carried pNext structures, which godray does not model, so replay ignores them"
                .to_owned(),
        );
    }
    let physical = state::physical_device_of_shared(device);
    let metrics = physical.map(fetch_metrics).unwrap_or_default();
    let metric_count = physical
        .and_then(state::physical_device_data)
        .and_then(|data| data.shader_instrumentation)
        .map(|properties| properties.num_metrics)
        .filter(|count| *count != 0)
        .unwrap_or_else(|| u32::try_from(metrics.len()).unwrap_or(u32::MAX));
    let handle = unsafe { *instrumentation };
    state::register_object_shared(
        device,
        ObjectKind::ShaderInstrumentation,
        handle as usize,
        Object::ShaderInstrumentation(ShaderInstrumentation {
            metric_count,
            metrics,
        }),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_shader_instrumentation_arm(
    device: vk::Device,
    instrumentation: u64,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_shader_instrumentation_arm,
        "vkDestroyShaderInstrumentationARM",
    ) else {
        return;
    };
    unsafe { destroy(device, instrumentation, allocator) };
    if instrumentation != 0 {
        state::destroy_object_shared(ObjectKind::ShaderInstrumentation, instrumentation as usize);
    }
}

fn instrumentation_id(instrumentation: u64, function: &str) -> Option<godray_core::ObjectId> {
    if instrumentation == 0 {
        return None;
    }
    let id = state::object_id_of(ObjectKind::ShaderInstrumentation, instrumentation as usize);
    if id.is_none() {
        state::blocker_now(format!(
            "{function} named a shader instrumentation object the capture does not hold"
        ));
        return None;
    }
    Some(id)
}

pub unsafe extern "system" fn cmd_begin_shader_instrumentation_arm(
    command_buffer: vk::CommandBuffer,
    instrumentation: u64,
) {
    state::with_command_buffer(
        command_buffer,
        |next, entry| {
            let Some(call) = next.cmd_begin_shader_instrumentation_arm else {
                return;
            };
            unsafe { call(command_buffer, instrumentation) };
            if !state::tables().capturing() {
                return;
            }
            let Some(id) =
                instrumentation_id(instrumentation, "vkCmdBeginShaderInstrumentationARM")
            else {
                return;
            };
            crate::layer::emit::instrumentation::begin(entry, id);
        },
        || {},
    );
}

pub unsafe extern "system" fn cmd_end_shader_instrumentation_arm(
    command_buffer: vk::CommandBuffer,
) {
    state::with_command_buffer(
        command_buffer,
        |next, entry| {
            let Some(call) = next.cmd_end_shader_instrumentation_arm else {
                return;
            };
            unsafe { call(command_buffer) };
            if !state::tables().capturing() {
                return;
            }
            crate::layer::emit::instrumentation::end(entry);
        },
        || {},
    );
}

fn metric_count(instrumentation: godray_core::ObjectId) -> Option<u32> {
    let Some(Object::ShaderInstrumentation(object)) = state::object_clone_of(instrumentation)
    else {
        return None;
    };
    (object.metric_count != 0).then_some(object.metric_count)
}

pub unsafe extern "system" fn get_shader_instrumentation_values_arm(
    device: vk::Device,
    instrumentation: u64,
    block_count: *mut u32,
    values: *mut std::ffi::c_void,
    flags: u32,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = state::next_function(
        next.get_shader_instrumentation_values_arm,
        "vkGetShaderInstrumentationValuesARM",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { get(device, instrumentation, block_count, values, flags) };
    if !state::tables().capturing()
        || !matches!(result, vk::Result::SUCCESS | vk::Result::INCOMPLETE)
        || block_count.is_null()
        || values.is_null()
    {
        return result;
    }
    let Some(id) = instrumentation_id(instrumentation, "vkGetShaderInstrumentationValuesARM")
    else {
        return result;
    };
    let Some(metrics) = metric_count(id) else {
        return result;
    };
    let count = unsafe { *block_count };
    if count == 0 {
        return result;
    }
    let Some(stride) = usize::try_from(metrics)
        .ok()
        .and_then(|metrics| metrics.checked_mul(8))
        .and_then(|bytes| bytes.checked_add(16))
    else {
        return result;
    };
    let Some(size) = (count as usize).checked_mul(stride) else {
        return result;
    };
    let data = unsafe { std::slice::from_raw_parts(values.cast::<u8>(), size) };
    let Some(blocks) = decode_blocks(data, metrics) else {
        state::warning_now(format!(
            "vkGetShaderInstrumentationValuesARM returned {size} bytes for {count} metric blocks of {metrics} metrics, which does not match the packed layout"
        ));
        return result;
    };
    state::tables().push_meta_record(Record::ShaderInstrumentationValues(
        ShaderInstrumentationValues {
            instrumentation: id,
            result: result.as_raw(),
            flags,
            metric_count: metrics,
            blocks: blocks
                .into_iter()
                .map(|block| ShaderInstrumentationMetricBlock {
                    result_index: block.result_index,
                    result_sub_index: block.result_sub_index,
                    stages: block.stages,
                    basic_block_index: block.basic_block_index,
                    counters: block.counters,
                })
                .collect(),
        },
    ));
    result
}

pub unsafe extern "system" fn clear_shader_instrumentation_metrics_arm(
    device: vk::Device,
    instrumentation: u64,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(clear) = next.clear_shader_instrumentation_metrics_arm else {
        return;
    };
    unsafe { clear(device, instrumentation) };
}
