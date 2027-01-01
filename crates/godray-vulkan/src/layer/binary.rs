use godray_core::ObjectKind;
use godray_model::vulkan::Object;
use godray_model::vulkan::binary::{
    PipelineBinary, PipelineBinaryCreateInfoKhr, PipelineBinaryDataInfoKhr,
    PipelineBinaryHandlesInfoKhr, PipelineBinaryKeyKhr,
};

use crate::layer::state::{self, ResourceEntry};

fn read_binary(
    next: &crate::layer::ffi::DeviceNext,
    device: ash::vk::Device,
    handle: u64,
) -> Option<PipelineBinary> {
    let get = next.get_pipeline_binary_data_khr?;
    let info = PipelineBinaryDataInfoKhr {
        s_type: godray_model::vulkan::binary::STRUCTURE_TYPE_PIPELINE_BINARY_DATA_INFO_KHR,
        p_next: std::ptr::null(),
        pipeline_binary: handle,
    };
    let mut key = PipelineBinaryKeyKhr::default();
    let mut size = 0usize;
    let first = unsafe { get(device, &info, &mut key, &mut size, std::ptr::null_mut()) };
    if first != ash::vk::Result::SUCCESS {
        return None;
    }
    let mut data = vec![0u8; size];
    let pointer = if data.is_empty() {
        std::ptr::null_mut()
    } else {
        data.as_mut_ptr().cast()
    };
    let second = unsafe { get(device, &info, &mut key, &mut size, pointer) };
    if second != ash::vk::Result::SUCCESS {
        return None;
    }
    data.truncate(size);
    Some(PipelineBinary {
        key: key.bytes().to_vec(),
        data,
    })
}

fn fallback_binary(info: &PipelineBinaryCreateInfoKhr, index: usize) -> Option<PipelineBinary> {
    if info.p_keys_and_data_info.is_null() {
        return None;
    }
    let keys_and_data = unsafe { &*info.p_keys_and_data_info };
    if index >= keys_and_data.binary_count as usize
        || keys_and_data.p_pipeline_binary_keys.is_null()
        || keys_and_data.p_pipeline_binary_data.is_null()
    {
        return None;
    }
    let key = unsafe { &*keys_and_data.p_pipeline_binary_keys.add(index) };
    let data = unsafe { &*keys_and_data.p_pipeline_binary_data.add(index) };
    let data = if data.data_size == 0 || data.p_data.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(data.p_data.cast::<u8>(), data.data_size) }.to_vec()
    };
    Some(PipelineBinary {
        key: key.bytes().to_vec(),
        data,
    })
}

pub unsafe extern "system" fn create_pipeline_binaries_khr(
    device: ash::vk::Device,
    create_info: *const PipelineBinaryCreateInfoKhr,
    allocator: *const ash::vk::AllocationCallbacks<'_>,
    handles: *mut PipelineBinaryHandlesInfoKhr,
) -> ash::vk::Result {
    let Some(next) = state::device_next(device) else {
        return ash::vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_pipeline_binaries_khr,
        "vkCreatePipelineBinariesKHR",
    ) else {
        return ash::vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, create_info, allocator, handles) };
    if result.as_raw() < 0
        || create_info.is_null()
        || handles.is_null()
        || !state::tables().capturing()
    {
        return result;
    }
    let info = unsafe { &*create_info };
    let output = unsafe { &*handles };
    if output.p_pipeline_binaries.is_null() || output.pipeline_binary_count == 0 {
        return result;
    }
    let count = output.pipeline_binary_count as usize;
    let output_handles = unsafe { std::slice::from_raw_parts(output.p_pipeline_binaries, count) };
    for (index, handle) in output_handles.iter().copied().enumerate() {
        if handle == 0 {
            continue;
        }
        let binary = read_binary(&next, device, handle).or_else(|| fallback_binary(info, index));
        let Some(binary) = binary else {
            state::blocker_now(format!(
                "vkCreatePipelineBinariesKHR created pipeline binary {index} but its key and data could not be read, so replay cannot recreate the pipeline binary"
            ));
            continue;
        };
        state::register_object_shared(
            device,
            ObjectKind::PipelineBinary,
            handle as usize,
            Object::PipelineBinary(binary),
            ResourceEntry::Other,
        );
    }
    result
}

pub unsafe extern "system" fn destroy_pipeline_binary_khr(
    device: ash::vk::Device,
    handle: u64,
    allocator: *const ash::vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_pipeline_binary_khr,
        "vkDestroyPipelineBinaryKHR",
    ) else {
        return;
    };
    unsafe { destroy(device, handle, allocator) };
    if handle != 0 {
        state::destroy_object_shared(ObjectKind::PipelineBinary, handle as usize);
    }
}

pub unsafe extern "system" fn get_pipeline_key_khr(
    device: ash::vk::Device,
    create_info: *const godray_model::vulkan::binary::PipelineCreateInfoKhr,
    key: *mut PipelineBinaryKeyKhr,
) -> ash::vk::Result {
    let Some(next) = state::device_next(device) else {
        return ash::vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = state::next_function(next.get_pipeline_key_khr, "vkGetPipelineKeyKHR") else {
        return ash::vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    unsafe { get(device, create_info, key) }
}

pub unsafe extern "system" fn get_pipeline_binary_data_khr(
    device: ash::vk::Device,
    info: *const PipelineBinaryDataInfoKhr,
    key: *mut PipelineBinaryKeyKhr,
    size: *mut usize,
    data: *mut std::ffi::c_void,
) -> ash::vk::Result {
    let Some(next) = state::device_next(device) else {
        return ash::vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(get) = state::next_function(
        next.get_pipeline_binary_data_khr,
        "vkGetPipelineBinaryDataKHR",
    ) else {
        return ash::vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    unsafe { get(device, info, key, size, data) }
}

pub unsafe extern "system" fn release_captured_pipeline_data_khr(
    device: ash::vk::Device,
    info: *const godray_model::vulkan::binary::ReleaseCapturedPipelineDataInfoKhr,
    allocator: *const ash::vk::AllocationCallbacks<'_>,
) -> ash::vk::Result {
    let Some(next) = state::device_next(device) else {
        return ash::vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(release) = state::next_function(
        next.release_captured_pipeline_data_khr,
        "vkReleaseCapturedPipelineDataKHR",
    ) else {
        return ash::vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    unsafe { release(device, info, allocator) }
}

pub fn object_id(handle: u64) -> Option<godray_core::ObjectId> {
    let id = state::object_id_of(ObjectKind::PipelineBinary, handle as usize);
    (!id.is_none()).then_some(id)
}

pub const STRUCTURE_TYPE_PIPELINE_BINARY_INFO_KHR: i32 = 1_000_483_002;
