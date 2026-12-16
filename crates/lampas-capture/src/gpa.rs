use ash::vk::{self, Handle};
use lampas_core::{ObjectId, ObjectKind};
use lampas_model::vulkan::gpa::{
    GpaClockModeInfo, GpaDeviceClockInfo, GpaPerfCounter, GpaSampleBeginInfo,
    GpaSampleBeginInfoAmd, GpaSession, GpaSessionAmd, GpaSessionCreateInfoAmd,
    MAX_GPA_PERF_COUNTERS, MAX_GPA_RESULT_BYTES, STRUCTURE_TYPE_GPA_DEVICE_CLOCK_MODE_INFO_AMD,
    STRUCTURE_TYPE_GPA_SAMPLE_BEGIN_INFO_AMD, STRUCTURE_TYPE_GPA_SESSION_CREATE_INFO_AMD,
};
use lampas_model::vulkan::{HostEventKind, Object};

use crate::state::{self, ResourceEntry};

fn session_of(handle: GpaSessionAmd, function: &str) -> Option<ObjectId> {
    if handle == 0 {
        return None;
    }
    let id = state::object_id_of(ObjectKind::GpaSession, handle as usize);
    if id.is_none() {
        state::blocker_now(format!(
            "{function} named a GPU Performance API session the capture does not hold"
        ));
        return None;
    }
    Some(id)
}

fn device_index(device: vk::Device) -> u32 {
    state::device_index_of_handle(device.as_raw() as usize).unwrap_or(0)
}

fn warn_unmodeled_chain(subject: &str, next: *const std::ffi::c_void) {
    if next.is_null() {
        return;
    }
    let mut types = Vec::new();
    unsafe { crate::ffi::chain_each(next, |structure_type| types.push(structure_type)) };
    state::warning_now(format!(
        "{subject} carries pNext structures {types:?}, which lampas does not model, so the replay ignores them"
    ));
}

pub(crate) fn capture_device_clock_info(
    info: &lampas_model::vulkan::gpa::GpaDeviceGetClockInfoAmd,
) -> Result<GpaDeviceClockInfo, String> {
    if info.s_type != lampas_model::vulkan::gpa::STRUCTURE_TYPE_GPA_DEVICE_GET_CLOCK_INFO_AMD {
        return Err(format!(
            "vkGetGpaDeviceClockInfoAMD carried structure type {} instead of VkGpaDeviceGetClockInfoAMD",
            info.s_type
        ));
    }
    Ok(GpaDeviceClockInfo {
        memory_clock_ratio_to_peak: info.memory_clock_ratio_to_peak,
        engine_clock_ratio_to_peak: info.engine_clock_ratio_to_peak,
        memory_clock_frequency: info.memory_clock_frequency,
        engine_clock_frequency: info.engine_clock_frequency,
    })
}

pub(crate) fn capture_sample_begin(
    info: &GpaSampleBeginInfoAmd,
) -> Result<GpaSampleBeginInfo, String> {
    if info.s_type != STRUCTURE_TYPE_GPA_SAMPLE_BEGIN_INFO_AMD {
        return Err(format!(
            "vkCmdBeginGpaSampleAMD carried structure type {} instead of VkGpaSampleBeginInfoAMD, so the command cannot be replayed",
            info.s_type
        ));
    }
    let count = info.perf_counter_count as usize;
    if count > MAX_GPA_PERF_COUNTERS {
        return Err(format!(
            "vkCmdBeginGpaSampleAMD requested {count} performance counters, above the {MAX_GPA_PERF_COUNTERS} counter capture limit"
        ));
    }
    let counters = if count == 0 {
        Vec::new()
    } else {
        if info.p_perf_counters.is_null() {
            return Err(
                "vkCmdBeginGpaSampleAMD carried a null pPerfCounters with a non-zero count"
                    .to_owned(),
            );
        }
        unsafe { std::slice::from_raw_parts(info.p_perf_counters, count) }
            .iter()
            .map(|counter| GpaPerfCounter {
                block_type: counter.block_type as u32,
                block_instance: counter.block_instance,
                event_id: counter.event_id,
            })
            .collect()
    };
    Ok(GpaSampleBeginInfo {
        sample_type: info.sample_type as u32,
        sample_internal_operations: info.sample_internal_operations != 0,
        cache_flush_on_counter_collection: info.cache_flush_on_counter_collection != 0,
        sq_shader_mask_enable: info.sq_shader_mask_enable != 0,
        sq_shader_mask: info.sq_shader_mask,
        perf_counters: counters,
        streaming_perf_trace_sample_interval: info.streaming_perf_trace_sample_interval,
        perf_counter_device_memory_limit: info.perf_counter_device_memory_limit,
        sq_thread_trace_enable: info.sq_thread_trace_enable != 0,
        sq_thread_trace_suppress_instruction_tokens: info
            .sq_thread_trace_suppress_instruction_tokens
            != 0,
        sq_thread_trace_device_memory_limit: info.sq_thread_trace_device_memory_limit,
        timing_pre_sample: info.timing_pre_sample,
        timing_post_sample: info.timing_post_sample,
    })
}

pub unsafe extern "system" fn create_gpa_session(
    device: vk::Device,
    create_info: *const GpaSessionCreateInfoAmd,
    allocator: *const vk::AllocationCallbacks<'_>,
    session: *mut GpaSessionAmd,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(next.create_gpa_session_amd, "vkCreateGpaSessionAMD")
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
    let info = unsafe { &*create_info };
    warn_unmodeled_chain("vkCreateGpaSessionAMD", info.p_next);
    if info.s_type != STRUCTURE_TYPE_GPA_SESSION_CREATE_INFO_AMD {
        state::blocker_now(format!(
            "vkCreateGpaSessionAMD carried structure type {} instead of VkGpaSessionCreateInfoAMD, so the session cannot be replayed",
            info.s_type
        ));
        return result;
    }
    let secondary_copy_source = if info.secondary_copy_source == 0 {
        None
    } else {
        session_of(info.secondary_copy_source, "vkCreateGpaSessionAMD")
    };
    let created = unsafe { *session };
    state::register_object_shared(
        device,
        ObjectKind::GpaSession,
        created as usize,
        Object::GpaSession(GpaSession {
            secondary_copy_source,
        }),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_gpa_session(
    device: vk::Device,
    session: GpaSessionAmd,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) =
        state::next_function(next.destroy_gpa_session_amd, "vkDestroyGpaSessionAMD")
    else {
        return;
    };
    unsafe { destroy(device, session, allocator) };
    if session != 0 {
        state::destroy_object_shared(ObjectKind::GpaSession, session as usize);
    }
}

pub unsafe extern "system" fn set_gpa_device_clock_mode(
    device: vk::Device,
    info: *mut lampas_model::vulkan::gpa::GpaDeviceClockModeInfoAmd,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(set) = state::next_function(
        next.set_gpa_device_clock_mode_amd,
        "vkSetGpaDeviceClockModeAMD",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { set(device, info) };
    if result != vk::Result::SUCCESS || info.is_null() || !state::tables().capturing() {
        return result;
    }
    let raw = unsafe { &*info };
    warn_unmodeled_chain("vkSetGpaDeviceClockModeAMD", raw.p_next);
    if raw.s_type != STRUCTURE_TYPE_GPA_DEVICE_CLOCK_MODE_INFO_AMD {
        state::warning_now(format!(
            "vkSetGpaDeviceClockModeAMD carried structure type {} instead of VkGpaDeviceClockModeInfoAMD",
            raw.s_type
        ));
        return result;
    }
    state::layer().record_host_wait(HostEventKind::GpaClockMode {
        device: device_index(device),
        info: GpaClockModeInfo {
            clock_mode: raw.clock_mode as u32,
            memory_clock_ratio_to_peak: raw.memory_clock_ratio_to_peak,
            engine_clock_ratio_to_peak: raw.engine_clock_ratio_to_peak,
        },
    });
    result
}

pub unsafe extern "system" fn get_gpa_device_clock_info(
    device: vk::Device,
    info: *mut lampas_model::vulkan::gpa::GpaDeviceGetClockInfoAmd,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = state::next_function(
        next.get_gpa_device_clock_info_amd,
        "vkGetGpaDeviceClockInfoAMD",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { get(device, info) };
    if result != vk::Result::SUCCESS || info.is_null() || !state::tables().capturing() {
        return result;
    }
    let raw = unsafe { &*info };
    warn_unmodeled_chain("vkGetGpaDeviceClockInfoAMD", raw.p_next.cast_const());
    let captured = match capture_device_clock_info(raw) {
        Ok(captured) => captured,
        Err(message) => {
            state::warning_now(message);
            return result;
        }
    };
    state::layer().record_host_wait(HostEventKind::GpaDeviceClockInfo {
        device: device_index(device),
        info: captured,
    });
    result
}

pub unsafe extern "system" fn get_gpa_session_status(
    device: vk::Device,
    session: GpaSessionAmd,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) =
        state::next_function(next.get_gpa_session_status_amd, "vkGetGpaSessionStatusAMD")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { get(device, session) };
    if !state::tables().capturing()
        || (result != vk::Result::SUCCESS && result != vk::Result::NOT_READY)
    {
        return result;
    }
    let Some(id) = session_of(session, "vkGetGpaSessionStatusAMD") else {
        return result;
    };
    state::layer().record_host_wait(HostEventKind::GpaSessionStatus {
        session: id,
        status: result.as_raw(),
    });
    result
}

pub unsafe extern "system" fn get_gpa_session_results(
    device: vk::Device,
    session: GpaSessionAmd,
    sample_id: u32,
    size: *mut usize,
    data: *mut std::ffi::c_void,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = state::next_function(
        next.get_gpa_session_results_amd,
        "vkGetGpaSessionResultsAMD",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let requested = if size.is_null() { 0 } else { unsafe { *size } };
    let result = unsafe { get(device, session, sample_id, size, data) };
    if result != vk::Result::SUCCESS || size.is_null() || !state::tables().capturing() {
        return result;
    }
    let Some(id) = session_of(session, "vkGetGpaSessionResultsAMD") else {
        return result;
    };
    let reported = unsafe { *size };
    let length = request_length(requested, reported, data.is_null());
    let data = if data.is_null() || length == 0 {
        Vec::new()
    } else if length > MAX_GPA_RESULT_BYTES {
        state::warning_now(format!(
            "vkGetGpaSessionResultsAMD returned {length} bytes for sample {sample_id} of GPU Performance API session #{}, above the {MAX_GPA_RESULT_BYTES} byte capture limit, so only its size was recorded",
            id.raw()
        ));
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length) }.to_vec()
    };
    state::layer().record_host_wait(HostEventKind::GpaSessionResults {
        session: id,
        sample_id,
        size: reported as u64,
        data,
    });
    result
}

pub(crate) fn request_length(requested: usize, reported: usize, size_query: bool) -> usize {
    if size_query {
        0
    } else {
        requested.min(reported)
    }
}

pub unsafe extern "system" fn reset_gpa_session(
    device: vk::Device,
    session: GpaSessionAmd,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(reset) = state::next_function(next.reset_gpa_session_amd, "vkResetGpaSessionAMD")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { reset(device, session) };
    if result != vk::Result::SUCCESS || !state::tables().capturing() {
        return result;
    }
    let Some(id) = session_of(session, "vkResetGpaSessionAMD") else {
        return result;
    };
    state::layer().record_host_wait(HostEventKind::GpaSessionReset { session: id });
    result
}

pub unsafe extern "system" fn cmd_begin_gpa_session(
    command_buffer: vk::CommandBuffer,
    session: GpaSessionAmd,
) -> vk::Result {
    state::with_command_buffer(
        command_buffer,
        |next, entry| {
            let Some(call) =
                state::next_function(next.cmd_begin_gpa_session_amd, "vkCmdBeginGpaSessionAMD")
            else {
                return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
            };
            let result = unsafe { call(command_buffer, session) };
            if result != vk::Result::SUCCESS || !state::tables().capturing() {
                return result;
            }
            let Some(id) = session_of(session, "vkCmdBeginGpaSessionAMD") else {
                return result;
            };
            crate::emit::gpa::begin_session(entry, id);
            result
        },
        || vk::Result::ERROR_INITIALIZATION_FAILED,
    )
}

pub unsafe extern "system" fn cmd_end_gpa_session(
    command_buffer: vk::CommandBuffer,
    session: GpaSessionAmd,
) -> vk::Result {
    state::with_command_buffer(
        command_buffer,
        |next, entry| {
            let Some(call) =
                state::next_function(next.cmd_end_gpa_session_amd, "vkCmdEndGpaSessionAMD")
            else {
                return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
            };
            let result = unsafe { call(command_buffer, session) };
            if result != vk::Result::SUCCESS || !state::tables().capturing() {
                return result;
            }
            let Some(id) = session_of(session, "vkCmdEndGpaSessionAMD") else {
                return result;
            };
            crate::emit::gpa::end_session(entry, id);
            result
        },
        || vk::Result::ERROR_INITIALIZATION_FAILED,
    )
}

pub unsafe extern "system" fn cmd_begin_gpa_sample(
    command_buffer: vk::CommandBuffer,
    session: GpaSessionAmd,
    info: *const GpaSampleBeginInfoAmd,
    sample_id: *mut u32,
) -> vk::Result {
    state::with_command_buffer(
        command_buffer,
        |next, entry| {
            let Some(call) =
                state::next_function(next.cmd_begin_gpa_sample_amd, "vkCmdBeginGpaSampleAMD")
            else {
                return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
            };
            let result = unsafe { call(command_buffer, session, info, sample_id) };
            if result != vk::Result::SUCCESS || !state::tables().capturing() {
                return result;
            }
            if info.is_null() || sample_id.is_null() {
                state::blocker_now(
                    "vkCmdBeginGpaSampleAMD carried a null sample begin info or sample ID pointer, so the sample cannot be replayed"
                        .to_owned(),
                );
                return result;
            }
            let Some(id) = session_of(session, "vkCmdBeginGpaSampleAMD") else {
                return result;
            };
            let raw = unsafe { &*info };
            warn_unmodeled_chain("vkCmdBeginGpaSampleAMD", raw.p_next);
            let captured = match capture_sample_begin(raw) {
                Ok(captured) => captured,
                Err(message) => {
                    state::blocker_now(message);
                    return result;
                }
            };
            let sample_id = unsafe { *sample_id };
            crate::emit::gpa::begin_sample(entry, id, &captured, sample_id);
            result
        },
        || vk::Result::ERROR_INITIALIZATION_FAILED,
    )
}

pub unsafe extern "system" fn cmd_end_gpa_sample(
    command_buffer: vk::CommandBuffer,
    session: GpaSessionAmd,
    sample_id: u32,
) {
    state::with_command_buffer(
        command_buffer,
        |next, entry| {
            let Some(call) =
                state::next_function(next.cmd_end_gpa_sample_amd, "vkCmdEndGpaSampleAMD")
            else {
                return;
            };
            unsafe { call(command_buffer, session, sample_id) };
            if !state::tables().capturing() {
                return;
            }
            let Some(id) = session_of(session, "vkCmdEndGpaSampleAMD") else {
                return;
            };
            crate::emit::gpa::end_sample(entry, id, sample_id);
        },
        || {},
    );
}

pub unsafe extern "system" fn cmd_copy_gpa_session_results(
    command_buffer: vk::CommandBuffer,
    session: GpaSessionAmd,
) {
    state::with_command_buffer(
        command_buffer,
        |next, entry| {
            let Some(call) = state::next_function(
                next.cmd_copy_gpa_session_results_amd,
                "vkCmdCopyGpaSessionResultsAMD",
            ) else {
                return;
            };
            unsafe { call(command_buffer, session) };
            if !state::tables().capturing() {
                return;
            }
            let Some(id) = session_of(session, "vkCmdCopyGpaSessionResultsAMD") else {
                return;
            };
            crate::emit::gpa::copy_session_results(entry, id);
        },
        || {},
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::vulkan::gpa::GpaPerfCounterAmd;

    #[test]
    fn captures_sample_begin_counters_and_rejects_malformed_inputs() {
        let counters = [
            GpaPerfCounterAmd {
                block_type: 22,
                block_instance: 0,
                event_id: 0,
            },
            GpaPerfCounterAmd {
                block_type: 5,
                block_instance: 2,
                event_id: 42,
            },
        ];
        let raw = GpaSampleBeginInfoAmd {
            s_type: STRUCTURE_TYPE_GPA_SAMPLE_BEGIN_INFO_AMD,
            p_next: std::ptr::null(),
            sample_type: 2,
            sample_internal_operations: 1,
            cache_flush_on_counter_collection: 0,
            sq_shader_mask_enable: 1,
            sq_shader_mask: 0x44,
            perf_counter_count: 2,
            p_perf_counters: counters.as_ptr(),
            streaming_perf_trace_sample_interval: 1024,
            perf_counter_device_memory_limit: 1 << 20,
            sq_thread_trace_enable: 0,
            sq_thread_trace_suppress_instruction_tokens: 1,
            sq_thread_trace_device_memory_limit: 2 << 20,
            timing_pre_sample: 0x100,
            timing_post_sample: 0x200,
        };
        let captured = capture_sample_begin(&raw).expect("captured sample info");
        assert_eq!(captured.sample_type, 2);
        assert!(captured.sample_internal_operations);
        assert!(!captured.cache_flush_on_counter_collection);
        assert!(captured.sq_shader_mask_enable);
        assert_eq!(captured.sq_shader_mask, 0x44);
        assert_eq!(
            captured.perf_counters,
            vec![
                GpaPerfCounter {
                    block_type: 22,
                    block_instance: 0,
                    event_id: 0,
                },
                GpaPerfCounter {
                    block_type: 5,
                    block_instance: 2,
                    event_id: 42,
                },
            ]
        );
        assert_eq!(captured.streaming_perf_trace_sample_interval, 1024);
        assert!(captured.sq_thread_trace_suppress_instruction_tokens);
        assert_eq!(captured.timing_pre_sample, 0x100);
        assert_eq!(captured.timing_post_sample, 0x200);

        let mut bad_type = raw;
        bad_type.s_type = 0;
        assert!(capture_sample_begin(&bad_type).is_err());
        let mut null_counters = raw;
        null_counters.p_perf_counters = std::ptr::null();
        assert!(capture_sample_begin(&null_counters).is_err());
        let mut too_many = raw;
        too_many.perf_counter_count = MAX_GPA_PERF_COUNTERS as u32 + 1;
        assert!(capture_sample_begin(&too_many).is_err());
    }

    #[test]
    fn result_length_respects_size_queries_and_capacity() {
        assert_eq!(request_length(64, 128, false), 64);
        assert_eq!(request_length(128, 64, false), 64);
        assert_eq!(request_length(0, 64, true), 0);
    }

    #[test]
    fn captures_device_clock_info_and_rejects_bad_structure_type() {
        let mut raw = lampas_model::vulkan::gpa::GpaDeviceGetClockInfoAmd {
            s_type: lampas_model::vulkan::gpa::STRUCTURE_TYPE_GPA_DEVICE_GET_CLOCK_INFO_AMD,
            p_next: std::ptr::null_mut(),
            memory_clock_ratio_to_peak: 0.5,
            engine_clock_ratio_to_peak: 0.25,
            memory_clock_frequency: 1200,
            engine_clock_frequency: 2400,
        };
        let captured = capture_device_clock_info(&raw).expect("clock info");
        assert_eq!(captured.memory_clock_ratio_to_peak, 0.5);
        assert_eq!(captured.engine_clock_ratio_to_peak, 0.25);
        assert_eq!(captured.memory_clock_frequency, 1200);
        assert_eq!(captured.engine_clock_frequency, 2400);
        raw.s_type = 0;
        assert!(capture_device_clock_info(&raw).is_err());
    }
}
