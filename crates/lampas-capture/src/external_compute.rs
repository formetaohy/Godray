use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use ash::vk::{self, Handle};
use lampas_core::ObjectKind;
use lampas_model::vulkan::external_compute::{
    ExternalComputeQueue, ExternalComputeQueueCreateInfoNv, ExternalComputeQueueDataParamsNv,
    ExternalComputeQueueDeviceCreateInfoNv, ExternalComputeQueueNv,
    MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES, STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_CREATE_INFO_NV,
    STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_DATA_PARAMS_NV,
    STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_DEVICE_CREATE_INFO_NV,
};
use lampas_model::vulkan::{HostEventKind, Object};

use crate::state::{self, ResourceEntry};

pub type FnCreateExternalComputeQueueNv = unsafe extern "system" fn(
    vk::Device,
    *const ExternalComputeQueueCreateInfoNv,
    *const c_void,
    *mut ExternalComputeQueueNv,
) -> vk::Result;
pub type FnDestroyExternalComputeQueueNv =
    unsafe extern "system" fn(vk::Device, ExternalComputeQueueNv, *const c_void);
pub type FnGetExternalComputeQueueDataNv = unsafe extern "system" fn(
    ExternalComputeQueueNv,
    *mut ExternalComputeQueueDataParamsNv,
    *mut c_void,
);

fn origins() -> &'static Mutex<BTreeMap<usize, vk::Device>> {
    static ORIGINS: OnceLock<Mutex<BTreeMap<usize, vk::Device>>> = OnceLock::new();
    ORIGINS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

pub fn device_create_info(info: &vk::DeviceCreateInfo<'_>) -> Option<u32> {
    let pointer = unsafe {
        crate::ffi::chain_find::<ExternalComputeQueueDeviceCreateInfoNv>(
            info.p_next,
            STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_DEVICE_CREATE_INFO_NV,
        )
    }?;
    Some(unsafe { (*pointer).reserved_external_queues })
}

pub unsafe extern "system" fn create_external_compute_queue(
    device: vk::Device,
    create_info: *const ExternalComputeQueueCreateInfoNv,
    allocator: *const vk::AllocationCallbacks<'_>,
    external_queue: *mut ExternalComputeQueueNv,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_external_compute_queue_nv,
        "vkCreateExternalComputeQueueNV",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe {
        create(
            device,
            create_info,
            allocator.cast::<c_void>(),
            external_queue,
        )
    };
    if result != vk::Result::SUCCESS || create_info.is_null() || external_queue.is_null() {
        return result;
    }
    let created = unsafe { *external_queue };
    if created == 0 {
        return result;
    }
    origins()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(usize::try_from(created).unwrap_or(usize::MAX), device);
    if !state::tables().capturing() {
        return result;
    }
    let info = unsafe { &*create_info };
    if !info.p_next.is_null() {
        state::blocker_now(
            "vkCreateExternalComputeQueueNV carried pNext structures, which lampas does not model"
                .to_owned(),
        );
    }
    if info.s_type != STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_CREATE_INFO_NV {
        state::blocker_now(format!(
            "vkCreateExternalComputeQueueNV carried structure type {} instead of VkExternalComputeQueueCreateInfoNV, so the external queue cannot be replayed",
            info.s_type
        ));
        return result;
    }
    let preferred_queue = match state::layer().queue_info(vk::Queue::from_raw(info.preferred_queue))
    {
        Some(queue) => queue.id,
        None => {
            state::blocker_now(format!(
                "vkCreateExternalComputeQueueNV named queue handle 0x{:x}, which the capture never retrieved through vkGetDeviceQueue, so the external queue cannot be replayed",
                info.preferred_queue
            ));
            0
        }
    };
    state::register_object_shared(
        device,
        ObjectKind::ExternalComputeQueue,
        usize::try_from(created).unwrap_or(usize::MAX),
        Object::ExternalComputeQueue(ExternalComputeQueue { preferred_queue }),
        ResourceEntry::Other,
    );
    result
}

pub unsafe extern "system" fn destroy_external_compute_queue(
    device: vk::Device,
    external_queue: ExternalComputeQueueNv,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_external_compute_queue_nv,
        "vkDestroyExternalComputeQueueNV",
    ) else {
        return;
    };
    unsafe { destroy(device, external_queue, allocator.cast::<c_void>()) };
    origins()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&usize::try_from(external_queue).unwrap_or(usize::MAX));
    state::destroy_object_shared(
        ObjectKind::ExternalComputeQueue,
        usize::try_from(external_queue).unwrap_or(usize::MAX),
    );
}

pub unsafe extern "system" fn get_external_compute_queue_data(
    external_queue: ExternalComputeQueueNv,
    params: *mut ExternalComputeQueueDataParamsNv,
    data: *mut c_void,
) {
    let handle = usize::try_from(external_queue).unwrap_or(usize::MAX);
    let Some(device) = origins()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&handle)
        .copied()
    else {
        return;
    };
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(get) = state::next_function(
        next.get_external_compute_queue_data_nv,
        "vkGetExternalComputeQueueDataNV",
    ) else {
        return;
    };
    unsafe { get(external_queue, params, data) };
    if !state::tables().capturing() || params.is_null() || data.is_null() {
        return;
    }
    let queue = state::object_id_of(ObjectKind::ExternalComputeQueue, handle);
    if queue.is_none() {
        state::warning_now(
            "vkGetExternalComputeQueueDataNV queried an external compute queue the capture never created"
                .to_owned(),
        );
        return;
    }
    let raw = unsafe { &*params };
    if !raw.p_next.is_null() {
        state::blocker_now(
            "vkGetExternalComputeQueueDataNV carried pNext structures, which lampas does not model"
                .to_owned(),
        );
        return;
    }
    if raw.s_type != STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_DATA_PARAMS_NV {
        state::blocker_now(format!(
            "vkGetExternalComputeQueueDataNV carried structure type {} instead of VkExternalComputeQueueDataParamsNV, so the read cannot be replayed",
            raw.s_type
        ));
        return;
    }
    let Some(properties) = state::physical_device_of_shared(device)
        .and_then(state::physical_device_data)
        .and_then(|data| data.external_compute_queue)
    else {
        state::blocker_now(
            "vkGetExternalComputeQueueDataNV was called but the capture did not record the physical device's external compute queue properties, so it cannot know how many data bytes to capture"
                .to_owned(),
        );
        return;
    };
    let length = properties.external_data_size as usize;
    if length > MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES {
        state::blocker_now(format!(
            "vkGetExternalComputeQueueDataNV writes {length} bytes, above the {MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES} byte capture limit"
        ));
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length) }.to_vec();
    state::layer().record_host_wait(HostEventKind::ExternalComputeQueueData {
        queue,
        device_index: raw.device_index,
        data: bytes,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_create_chain_reads_reserved_external_queue_count() {
        let request = ExternalComputeQueueDeviceCreateInfoNv {
            s_type: STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_DEVICE_CREATE_INFO_NV,
            p_next: std::ptr::null(),
            reserved_external_queues: 3,
        };
        let info = vk::DeviceCreateInfo {
            p_next: std::ptr::from_ref(&request).cast(),
            ..Default::default()
        };
        assert_eq!(device_create_info(&info), Some(3));
        let empty = vk::DeviceCreateInfo::default();
        assert_eq!(device_create_info(&empty), None);
    }
}
