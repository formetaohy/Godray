use std::ffi::c_void;

use ash::vk::{self, Handle};
use godray_core::ObjectKind;
use godray_model::vulkan::{InternalHandle, InternalHandleTarget};

use crate::layer::state;

fn record(target: InternalHandleTarget, p_handle: *const *mut c_void) {
    if p_handle.is_null() || !state::tables().capturing() {
        return;
    }
    let handle = unsafe { *p_handle };
    if handle.is_null() {
        state::warning_now(format!(
            "vkGet{}InternalHandleNV returned a null handle",
            target_name(target)
        ));
        return;
    }
    state::tables().push_meta_record(godray_model::Record::InternalHandle(InternalHandle {
        target,
        handle: handle as usize as u64,
    }));
}

fn target_name(target: InternalHandleTarget) -> &'static str {
    match target {
        InternalHandleTarget::PhysicalDevice(_) => "PhysicalDevice",
        InternalHandleTarget::Device(_) => "Device",
        InternalHandleTarget::Queue(_) => "Queue",
        InternalHandleTarget::CommandBuffer(_) => "CommandBuffer",
    }
}

pub unsafe extern "system" fn get_physical_device_internal_handle_nv(
    physical_device: vk::PhysicalDevice,
    p_handle: *mut *mut c_void,
) {
    let Some(instance) = state::instance_for_physical_device(physical_device) else {
        return;
    };
    let Some(next) = state::instance_next(instance) else {
        return;
    };
    let Some(get) = state::next_function(
        next.get_physical_device_internal_handle_nv,
        "vkGetPhysicalDeviceInternalHandleNV",
    ) else {
        return;
    };
    unsafe { get(physical_device, p_handle) };
    if p_handle.is_null() || !state::tables().capturing() {
        return;
    }
    let index = state::physical_device_index_shared(physical_device);
    record(InternalHandleTarget::PhysicalDevice(index), p_handle);
}

pub unsafe extern "system" fn get_device_internal_handle_nv(
    device: vk::Device,
    p_handle: *mut *mut c_void,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(get) = state::next_function(
        next.get_device_internal_handle_nv,
        "vkGetDeviceInternalHandleNV",
    ) else {
        return;
    };
    unsafe { get(device, p_handle) };
    if p_handle.is_null() || !state::tables().capturing() {
        return;
    }
    let Some(index) = state::device_index_of_handle(device.as_raw() as usize) else {
        state::warning_now(
            "vkGetDeviceInternalHandleNV queried a device whose creation the capture did not record"
                .to_owned(),
        );
        return;
    };
    record(InternalHandleTarget::Device(index), p_handle);
}

pub unsafe extern "system" fn get_queue_internal_handle_nv(
    queue: vk::Queue,
    p_handle: *mut *mut c_void,
) {
    let Some(data) = state::queue_data_of(queue) else {
        return;
    };
    let Some(get) = state::next_function(
        data.next.get_queue_internal_handle_nv,
        "vkGetQueueInternalHandleNV",
    ) else {
        return;
    };
    unsafe { get(queue, p_handle) };
    if p_handle.is_null() || !state::tables().capturing() {
        return;
    }
    record(InternalHandleTarget::Queue(data.info.id), p_handle);
}

pub unsafe extern "system" fn get_command_buffer_internal_handle_nv(
    command_buffer: vk::CommandBuffer,
    p_handle: *mut *mut c_void,
) {
    state::with_command_buffer(
        command_buffer,
        |next, _entry| {
            let Some(get) = state::next_function(
                next.get_command_buffer_internal_handle_nv,
                "vkGetCommandBufferInternalHandleNV",
            ) else {
                return;
            };
            unsafe { get(command_buffer, p_handle) };
            if p_handle.is_null() || !state::tables().capturing() {
                return;
            }
            let id = state::object_id_or_none(
                ObjectKind::CommandBuffer,
                command_buffer.as_raw() as usize,
            );
            if id.is_none() {
                state::warning_now(
                    "vkGetCommandBufferInternalHandleNV queried a command buffer whose allocation the capture did not record"
                        .to_owned(),
                );
                return;
            }
            record(InternalHandleTarget::CommandBuffer(id), p_handle);
        },
        || {},
    );
}
