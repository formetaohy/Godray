use std::ffi::c_void;
use std::sync::atomic::Ordering;

use ash::vk;
use lampas_format::SectionKind;
use lampas_model::Record;
use lampas_model::vulkan::fault::{QUERY_EXT_INFO, QUERY_KHR_DEBUG_INFO, QUERY_KHR_REPORTS};
use lampas_model::vulkan::{DeviceFaultEvent, FaultAddress, FaultReport, FaultVendorInfo};

use crate::state;

pub const VK_MAX_DESCRIPTION_SIZE: usize = 256;

pub const STRUCTURE_TYPE_DEVICE_FAULT_SHADER_ABORT_MESSAGE_INFO_KHR: i32 = 1_000_233_001;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DeviceFaultAddressInfo {
    pub address_type: i32,
    pub reported_address: u64,
    pub address_precision: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DeviceFaultVendorInfo {
    pub description: [u8; VK_MAX_DESCRIPTION_SIZE],
    pub vendor_fault_code: u64,
    pub vendor_fault_data: u64,
}

impl Default for DeviceFaultVendorInfo {
    fn default() -> Self {
        Self {
            description: [0; VK_MAX_DESCRIPTION_SIZE],
            vendor_fault_code: 0,
            vendor_fault_data: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DeviceFaultInfoKhr {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub flags: u32,
    pub group_id: u64,
    pub description: [u8; VK_MAX_DESCRIPTION_SIZE],
    pub fault_address_info: DeviceFaultAddressInfo,
    pub instruction_address_info: DeviceFaultAddressInfo,
    pub vendor_info: DeviceFaultVendorInfo,
}

#[repr(C)]
pub struct DeviceFaultDebugInfoKhr {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub vendor_binary_size: u32,
    pub p_vendor_binary_data: *mut c_void,
}

#[repr(C)]
pub struct DeviceFaultShaderAbortMessageInfoKhr {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub message_data_size: u64,
    pub p_message_data: *mut c_void,
}

#[repr(C)]
pub struct DeviceFaultCountsExt {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub address_info_count: u32,
    pub vendor_info_count: u32,
    pub vendor_binary_size: u64,
}

#[repr(C)]
pub struct DeviceFaultInfoExt {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub description: [u8; VK_MAX_DESCRIPTION_SIZE],
    pub p_address_infos: *mut DeviceFaultAddressInfo,
    pub p_vendor_infos: *mut DeviceFaultVendorInfo,
    pub p_vendor_binary_data: *mut c_void,
}

pub type FnGetDeviceFaultInfoExt = unsafe extern "system" fn(
    vk::Device,
    *mut DeviceFaultCountsExt,
    *mut DeviceFaultInfoExt,
) -> vk::Result;
pub type FnGetDeviceFaultReportsKhr =
    unsafe extern "system" fn(vk::Device, u64, *mut u32, *mut DeviceFaultInfoKhr) -> vk::Result;
pub type FnGetDeviceFaultDebugInfoKhr =
    unsafe extern "system" fn(vk::Device, *mut DeviceFaultDebugInfoKhr) -> vk::Result;

const _: () = {
    assert!(std::mem::size_of::<DeviceFaultAddressInfo>() == 24);
    assert!(std::mem::size_of::<DeviceFaultVendorInfo>() == 272);
    assert!(std::mem::size_of::<DeviceFaultInfoKhr>() == 608);
    assert!(std::mem::size_of::<DeviceFaultDebugInfoKhr>() == 32);
    assert!(std::mem::size_of::<DeviceFaultShaderAbortMessageInfoKhr>() == 32);
    assert!(std::mem::size_of::<DeviceFaultCountsExt>() == 32);
    assert!(std::mem::size_of::<DeviceFaultInfoExt>() == 296);
};

fn description(bytes: &[u8; VK_MAX_DESCRIPTION_SIZE]) -> String {
    let end = bytes
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn address(value: &DeviceFaultAddressInfo) -> FaultAddress {
    FaultAddress {
        address_type: value.address_type as u32,
        reported_address: value.reported_address,
        address_precision: value.address_precision,
    }
}

fn vendor_info(value: &DeviceFaultVendorInfo) -> FaultVendorInfo {
    FaultVendorInfo {
        description: description(&value.description),
        vendor_fault_code: value.vendor_fault_code,
        vendor_fault_data: value.vendor_fault_data,
    }
}

fn bytes(pointer: *const c_void, size: u64) -> Option<Vec<u8>> {
    if pointer.is_null() || size == 0 {
        return None;
    }
    let size = usize::try_from(size).ok()?;
    Some(unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec())
}

fn publish(event: DeviceFaultEvent) {
    let record = Record::DeviceFault(event);
    if state::tables().capturing() {
        state::tables().push_meta_record(record);
        return;
    }
    append_completed(record);
}

fn append_completed(record: Record) {
    let Some(path) = state::tables()
        .request
        .as_ref()
        .map(|request| request.path.clone())
    else {
        return;
    };
    if !path.is_file() {
        return;
    }
    let id = record.chunk_id();
    let category = record.category();
    let payload = match record.encode() {
        Ok(payload) => payload,
        Err(error) => {
            eprintln!("w capture fault record could not be encoded: {error}");
            return;
        }
    };
    if let Err(error) =
        lampas_format::append_record(&path, SectionKind::Objects, id, category, &payload)
    {
        eprintln!(
            "w capture fault record could not be appended to {}: {error}",
            path.display()
        );
    }
}

pub fn device_lost(context: &str, result: vk::Result) {
    if state::tables()
        .device_lost_recorded
        .swap(true, Ordering::AcqRel)
    {
        return;
    }
    let event = DeviceFaultEvent {
        query: QUERY_EXT_INFO,
        result: result.as_raw(),
        timeout: 0,
        description: format!("{context} returned {result:?}"),
        call_stack: lampas_core::capture(0),
        ..Default::default()
    };
    if state::tables().capturing() {
        state::tables().push_meta_record(Record::DeviceFault(event));
        state::layer().emergency_capture();
    } else {
        publish(event);
    }
}

fn has_report_data(event: &DeviceFaultEvent) -> bool {
    !event.description.is_empty()
        || !event.address_infos.is_empty()
        || !event.vendor_infos.is_empty()
        || !event.reports.is_empty()
        || !event.vendor_binary.is_empty()
        || !event.abort_message.is_empty()
}

pub unsafe extern "system" fn get_device_fault_info_ext(
    device: vk::Device,
    counts: *mut DeviceFaultCountsExt,
    info: *mut DeviceFaultInfoExt,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) =
        state::next_function(next.get_device_fault_info_ext, "vkGetDeviceFaultInfoEXT")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(device, counts, info) };
    if !matches!(result, vk::Result::SUCCESS | vk::Result::INCOMPLETE)
        || counts.is_null()
        || info.is_null()
    {
        return result;
    }
    let counts = unsafe { &*counts };
    let info = unsafe { &*info };
    let address_infos = if counts.address_info_count != 0 && !info.p_address_infos.is_null() {
        unsafe {
            std::slice::from_raw_parts(info.p_address_infos, counts.address_info_count as usize)
        }
        .iter()
        .map(address)
        .collect()
    } else {
        Vec::new()
    };
    let vendor_infos = if counts.vendor_info_count != 0 && !info.p_vendor_infos.is_null() {
        unsafe {
            std::slice::from_raw_parts(info.p_vendor_infos, counts.vendor_info_count as usize)
        }
        .iter()
        .map(vendor_info)
        .collect()
    } else {
        Vec::new()
    };
    let event = DeviceFaultEvent {
        query: QUERY_EXT_INFO,
        result: result.as_raw(),
        timeout: 0,
        description: description(&info.description),
        address_infos,
        vendor_infos,
        reports: Vec::new(),
        vendor_binary: bytes(
            info.p_vendor_binary_data.cast_const(),
            counts.vendor_binary_size,
        )
        .unwrap_or_default(),
        abort_message: Vec::new(),
        call_stack: lampas_core::capture(0),
    };
    if has_report_data(&event) {
        publish(event);
    }
    result
}

pub unsafe extern "system" fn get_device_fault_reports_khr(
    device: vk::Device,
    timeout: u64,
    counts: *mut u32,
    infos: *mut DeviceFaultInfoKhr,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) = state::next_function(
        next.get_device_fault_reports_khr,
        "vkGetDeviceFaultReportsKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(device, timeout, counts, infos) };
    if !matches!(result, vk::Result::SUCCESS | vk::Result::INCOMPLETE)
        || counts.is_null()
        || infos.is_null()
    {
        return result;
    }
    let count = unsafe { *counts };
    if count == 0 {
        return result;
    }
    let infos = unsafe { std::slice::from_raw_parts(infos, count as usize) };
    let reports = infos
        .iter()
        .map(|info| FaultReport {
            flags: info.flags,
            group_id: info.group_id,
            description: description(&info.description),
            fault_address: address(&info.fault_address_info),
            instruction_address: address(&info.instruction_address_info),
            vendor_info: vendor_info(&info.vendor_info),
        })
        .collect::<Vec<_>>();
    publish(DeviceFaultEvent {
        query: QUERY_KHR_REPORTS,
        result: result.as_raw(),
        timeout,
        reports,
        call_stack: lampas_core::capture(0),
        ..Default::default()
    });
    result
}

pub unsafe extern "system" fn get_device_fault_debug_info_khr(
    device: vk::Device,
    debug_info: *mut DeviceFaultDebugInfoKhr,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) = state::next_function(
        next.get_device_fault_debug_info_khr,
        "vkGetDeviceFaultDebugInfoKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(device, debug_info) };
    if !matches!(result, vk::Result::SUCCESS | vk::Result::INCOMPLETE) || debug_info.is_null() {
        return result;
    }
    let info = unsafe { &mut *debug_info };
    let vendor_binary = bytes(
        info.p_vendor_binary_data.cast_const(),
        u64::from(info.vendor_binary_size),
    )
    .unwrap_or_default();
    let mut abort_message = Vec::new();
    if let Some(abort) = unsafe {
        crate::ffi::chain_find::<DeviceFaultShaderAbortMessageInfoKhr>(
            info.p_next.cast_const(),
            STRUCTURE_TYPE_DEVICE_FAULT_SHADER_ABORT_MESSAGE_INFO_KHR,
        )
    } {
        let abort = unsafe { &*abort };
        abort_message =
            bytes(abort.p_message_data.cast_const(), abort.message_data_size).unwrap_or_default();
    }
    let event = DeviceFaultEvent {
        query: QUERY_KHR_DEBUG_INFO,
        result: result.as_raw(),
        timeout: 0,
        vendor_binary,
        abort_message,
        call_stack: lampas_core::capture(0),
        ..Default::default()
    };
    if has_report_data(&event) {
        publish(event);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fault_records_convert_ext_and_khr_reports_with_descriptions() {
        let mut description_bytes = [0u8; VK_MAX_DESCRIPTION_SIZE];
        description_bytes[..5].copy_from_slice(b"read!");
        let address_info = DeviceFaultAddressInfo {
            address_type: 1,
            reported_address: 0x1234,
            address_precision: 0x1000,
        };
        let vendor = DeviceFaultVendorInfo {
            description: description_bytes,
            vendor_fault_code: 7,
            vendor_fault_data: 9,
        };
        let mut raw_description = [0u8; VK_MAX_DESCRIPTION_SIZE];
        raw_description[..4].copy_from_slice(b"oops");
        let info = DeviceFaultInfoKhr {
            s_type: 0,
            p_next: std::ptr::null_mut(),
            flags: 0x0f,
            group_id: 42,
            description: raw_description,
            fault_address_info: address_info,
            instruction_address_info: DeviceFaultAddressInfo {
                address_type: 5,
                reported_address: 0x2000,
                address_precision: 0x10,
            },
            vendor_info: vendor,
        };
        assert_eq!(info.flags, 0x0f);
        let report = FaultReport {
            flags: info.flags,
            group_id: info.group_id,
            description: description(&info.description),
            fault_address: address(&info.fault_address_info),
            instruction_address: address(&info.instruction_address_info),
            vendor_info: vendor_info(&info.vendor_info),
        };
        assert_eq!(report.description, "oops");
        assert_eq!(report.fault_address.reported_address, 0x1234);
        assert_eq!(report.instruction_address.address_type, 5);
        assert_eq!(report.vendor_info.description, "read!");
        assert_eq!(report.vendor_info.vendor_fault_code, 7);
        assert_eq!(offset_of_description(), 32);
    }

    fn offset_of_description() -> usize {
        std::mem::offset_of!(DeviceFaultInfoKhr, description)
    }
}
