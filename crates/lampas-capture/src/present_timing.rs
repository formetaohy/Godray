use std::ffi::c_void;

use ash::vk::{self, Handle};
use lampas_core::ObjectKind;
use lampas_model::Record;
use lampas_model::vulkan::PresentTimingRequest;
use lampas_model::vulkan::present_timing::{
    PastPresentationTiming, PresentStageTime, PresentTimingEvent, TimeDomainEntry,
};

use crate::state;

pub const STRUCTURE_TYPE_PRESENT_TIMINGS_INFO_EXT: i32 = 1_000_208_003;
pub const STRUCTURE_TYPE_PRESENT_ID_2_KHR: i32 = 1_000_479_001;
pub const STRUCTURE_TYPE_PRESENT_ID_KHR: i32 = 1_000_294_000;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PresentTimingInfoExt {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u32,
    pub target_time: u64,
    pub time_domain_id: u64,
    pub present_stage_queries: u32,
    pub target_time_domain_present_stage: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PresentTimingsInfoExt {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub swapchain_count: u32,
    pub p_timing_infos: *const PresentTimingInfoExt,
}

#[repr(C)]
pub struct SwapchainTimingPropertiesExt {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub refresh_duration: u64,
    pub refresh_interval: u64,
}

#[repr(C)]
pub struct SwapchainTimeDomainPropertiesExt {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub time_domain_count: u32,
    pub p_time_domains: *mut i32,
    pub p_time_domain_ids: *mut u64,
}

#[repr(C)]
pub struct PastPresentationTimingInfoExt {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u32,
    pub swapchain: vk::SwapchainKHR,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PresentStageTimeExt {
    pub stage: u32,
    pub time: u64,
}

#[repr(C)]
pub struct PastPresentationTimingExt {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub present_id: u64,
    pub target_time: u64,
    pub present_stage_count: u32,
    pub p_present_stages: *mut PresentStageTimeExt,
    pub time_domain: i32,
    pub time_domain_id: u64,
    pub report_complete: u32,
}

#[repr(C)]
pub struct PastPresentationTimingPropertiesExt {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub timing_properties_counter: u64,
    pub time_domains_counter: u64,
    pub presentation_timing_count: u32,
    pub p_presentation_timings: *mut PastPresentationTimingExt,
}

#[repr(C)]
struct PresentId {
    s_type: i32,
    p_next: *const c_void,
    swapchain_count: u32,
    p_present_ids: *const u64,
}

pub type FnSetSwapchainPresentTimingQueueSize =
    unsafe extern "system" fn(vk::Device, vk::SwapchainKHR, u32) -> vk::Result;
pub type FnGetSwapchainTimingProperties = unsafe extern "system" fn(
    vk::Device,
    vk::SwapchainKHR,
    *mut SwapchainTimingPropertiesExt,
    *mut u64,
) -> vk::Result;
pub type FnGetSwapchainTimeDomainProperties = unsafe extern "system" fn(
    vk::Device,
    vk::SwapchainKHR,
    *mut SwapchainTimeDomainPropertiesExt,
    *mut u64,
) -> vk::Result;
pub type FnGetPastPresentationTiming = unsafe extern "system" fn(
    vk::Device,
    *const PastPresentationTimingInfoExt,
    *mut PastPresentationTimingPropertiesExt,
) -> vk::Result;

const _: () = {
    assert!(std::mem::size_of::<PresentTimingInfoExt>() == 48);
    assert!(std::mem::size_of::<PresentTimingsInfoExt>() == 32);
    assert!(std::mem::size_of::<SwapchainTimingPropertiesExt>() == 32);
    assert!(std::mem::size_of::<SwapchainTimeDomainPropertiesExt>() == 40);
    assert!(std::mem::size_of::<PastPresentationTimingInfoExt>() == 32);
    assert!(std::mem::size_of::<PresentStageTimeExt>() == 16);
    assert!(std::mem::size_of::<PastPresentationTimingExt>() == 72);
    assert!(std::mem::size_of::<PastPresentationTimingPropertiesExt>() == 48);
};

fn swapchain_id(swapchain: vk::SwapchainKHR) -> lampas_core::ObjectId {
    state::object_id_or_none(ObjectKind::Swapchain, swapchain.as_raw() as usize)
}

fn push(event: PresentTimingEvent) {
    if !state::tables().capturing() {
        return;
    }
    state::tables().push_meta_record(Record::PresentTiming(event));
}

pub fn present_id(info: &vk::PresentInfoKHR<'_>) -> u64 {
    for s_type in [
        STRUCTURE_TYPE_PRESENT_ID_2_KHR,
        STRUCTURE_TYPE_PRESENT_ID_KHR,
    ] {
        let Some(pointer) = (unsafe { crate::ffi::chain_find::<PresentId>(info.p_next, s_type) })
        else {
            continue;
        };
        let present = unsafe { &*pointer };
        if present.p_present_ids.is_null() || present.swapchain_count == 0 {
            return 0;
        }
        return unsafe { *present.p_present_ids };
    }
    0
}

pub fn present_timings(info: &vk::PresentInfoKHR<'_>) -> Vec<Option<PresentTimingRequest>> {
    let count = info.swapchain_count as usize;
    let Some(pointer) = (unsafe {
        crate::ffi::chain_find::<PresentTimingsInfoExt>(
            info.p_next,
            STRUCTURE_TYPE_PRESENT_TIMINGS_INFO_EXT,
        )
    }) else {
        return vec![None; count];
    };
    let timings = unsafe { &*pointer };
    if timings.swapchain_count as usize != count || (count != 0 && timings.p_timing_infos.is_null())
    {
        state::warning_now(format!(
            "VkPresentTimingsInfoEXT carried {} timing infos for {} swapchains, so the present timing request was not recorded",
            timings.swapchain_count, count
        ));
        return vec![None; count];
    }
    if count == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(timings.p_timing_infos, count) }
        .iter()
        .map(|timing| {
            Some(PresentTimingRequest {
                flags: timing.flags,
                target_time: timing.target_time,
                time_domain_id: timing.time_domain_id,
                present_stage_queries: timing.present_stage_queries,
                target_time_domain_present_stage: timing.target_time_domain_present_stage,
            })
        })
        .collect()
}

pub unsafe extern "system" fn set_swapchain_present_timing_queue_size(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    size: u32,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) = state::next_function(
        next.set_swapchain_present_timing_queue_size_ext,
        "vkSetSwapchainPresentTimingQueueSizeEXT",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(device, swapchain, size) };
    if state::tables().capturing() {
        push(PresentTimingEvent::QueueSize {
            swapchain: swapchain_id(swapchain),
            result: result.as_raw(),
            size,
        });
    }
    result
}

pub unsafe extern "system" fn get_swapchain_timing_properties(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    properties: *mut SwapchainTimingPropertiesExt,
    counter: *mut u64,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) = state::next_function(
        next.get_swapchain_timing_properties_ext,
        "vkGetSwapchainTimingPropertiesEXT",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(device, swapchain, properties, counter) };
    if !state::tables().capturing() || properties.is_null() {
        return result;
    }
    let properties = unsafe { &*properties };
    let success = result == vk::Result::SUCCESS;
    push(PresentTimingEvent::TimingProperties {
        swapchain: swapchain_id(swapchain),
        result: result.as_raw(),
        counter: (!counter.is_null()).then(|| unsafe { *counter }),
        refresh_duration: success.then_some(properties.refresh_duration),
        refresh_interval: success.then_some(properties.refresh_interval),
    });
    result
}

pub unsafe extern "system" fn get_swapchain_time_domain_properties(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    properties: *mut SwapchainTimeDomainPropertiesExt,
    counter: *mut u64,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) = state::next_function(
        next.get_swapchain_time_domain_properties_ext,
        "vkGetSwapchainTimeDomainPropertiesEXT",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(device, swapchain, properties, counter) };
    if !state::tables().capturing() || properties.is_null() {
        return result;
    }
    let properties = unsafe { &*properties };
    let mut domains = Vec::new();
    if !properties.p_time_domains.is_null() && !properties.p_time_domain_ids.is_null() {
        let count = properties.time_domain_count as usize;
        for index in 0..count {
            domains.push(TimeDomainEntry {
                time_domain: unsafe { *properties.p_time_domains.add(index) } as u32,
                time_domain_id: unsafe { *properties.p_time_domain_ids.add(index) },
            });
        }
    }
    if domains.is_empty() && !counter.is_null() && result != vk::Result::SUCCESS {
        return result;
    }
    push(PresentTimingEvent::TimeDomains {
        swapchain: swapchain_id(swapchain),
        result: result.as_raw(),
        counter: (!counter.is_null()).then(|| unsafe { *counter }),
        domains,
    });
    result
}

pub unsafe extern "system" fn get_past_presentation_timing(
    device: vk::Device,
    info: *const PastPresentationTimingInfoExt,
    properties: *mut PastPresentationTimingPropertiesExt,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) = state::next_function(
        next.get_past_presentation_timing_ext,
        "vkGetPastPresentationTimingEXT",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(device, info, properties) };
    if !state::tables().capturing() || info.is_null() || properties.is_null() {
        return result;
    }
    let info = unsafe { &*info };
    let properties = unsafe { &*properties };
    let count = properties.presentation_timing_count as usize;
    let mut timings = Vec::new();
    if count != 0 && !properties.p_presentation_timings.is_null() {
        let entries =
            unsafe { std::slice::from_raw_parts(properties.p_presentation_timings, count) };
        for entry in entries {
            let stage_count = entry.present_stage_count as usize;
            let stages = if stage_count != 0 && !entry.p_present_stages.is_null() {
                unsafe { std::slice::from_raw_parts(entry.p_present_stages, stage_count) }
                    .iter()
                    .map(|stage| PresentStageTime {
                        stage: stage.stage,
                        time: stage.time,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            timings.push(PastPresentationTiming {
                present_id: entry.present_id,
                target_time: entry.target_time,
                stages,
                time_domain: entry.time_domain as u32,
                time_domain_id: entry.time_domain_id,
                report_complete: entry.report_complete != 0,
            });
        }
    }
    if timings.is_empty() && result == vk::Result::SUCCESS {
        return result;
    }
    push(PresentTimingEvent::PastTimings {
        swapchain: swapchain_id(info.swapchain),
        result: result.as_raw(),
        timing_properties_counter: properties.timing_properties_counter,
        time_domains_counter: properties.time_domains_counter,
        timings,
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::vulkan::present_timing::PresentTimingEvent;

    #[test]
    fn present_id_and_timings_reads_chained_structures() {
        let ids = [11u64, 22];
        let present_ids = PresentId {
            s_type: STRUCTURE_TYPE_PRESENT_ID_2_KHR,
            p_next: std::ptr::null(),
            swapchain_count: 2,
            p_present_ids: ids.as_ptr(),
        };
        let timing_infos = [
            PresentTimingInfoExt {
                s_type: 0,
                p_next: std::ptr::null(),
                flags: 1,
                target_time: 5,
                time_domain_id: 7,
                present_stage_queries: 3,
                target_time_domain_present_stage: 1,
            },
            PresentTimingInfoExt {
                s_type: 0,
                p_next: std::ptr::null(),
                flags: 0,
                target_time: 6,
                time_domain_id: 8,
                present_stage_queries: 4,
                target_time_domain_present_stage: 2,
            },
        ];
        let timings = PresentTimingsInfoExt {
            s_type: STRUCTURE_TYPE_PRESENT_TIMINGS_INFO_EXT,
            p_next: std::ptr::from_ref(&present_ids).cast(),
            swapchain_count: 2,
            p_timing_infos: timing_infos.as_ptr(),
        };
        let swapchains = [vk::SwapchainKHR::from_raw(1), vk::SwapchainKHR::from_raw(2)];
        let images = [1u32, 2];
        let info = vk::PresentInfoKHR {
            swapchain_count: 2,
            p_swapchains: swapchains.as_ptr(),
            p_image_indices: images.as_ptr(),
            p_next: std::ptr::from_ref(&timings).cast(),
            ..Default::default()
        };
        assert_eq!(present_timings(&info).len(), 2);
        assert_eq!(present_id(&info), 11);
        let timings_vec = present_timings(&info);
        assert_eq!(
            timings_vec[0],
            Some(PresentTimingRequest {
                flags: 1,
                target_time: 5,
                time_domain_id: 7,
                present_stage_queries: 3,
                target_time_domain_present_stage: 1
            })
        );
        assert_eq!(timings_vec[1].expect("second timing").target_time, 6);
        let empty = vk::PresentInfoKHR::default();
        assert_eq!(present_id(&empty), 0);
        assert!(present_timings(&empty).is_empty());
    }

    #[test]
    fn present_timing_event_encodes_through_capture_record() {
        let event = PresentTimingEvent::PastTimings {
            swapchain: lampas_core::ObjectId::from_raw(4),
            result: 0,
            timing_properties_counter: 1,
            time_domains_counter: 2,
            timings: vec![PastPresentationTiming {
                present_id: 9,
                target_time: 10,
                stages: vec![PresentStageTime { stage: 1, time: 20 }],
                time_domain: 1_000_208_000,
                time_domain_id: 3,
                report_complete: true,
            }],
        };
        let record = Record::PresentTiming(event);
        let bytes = record.encode().unwrap();
        let decoded = Record::decode(record.chunk_id(), &bytes).unwrap();
        assert_eq!(decoded.encode().unwrap(), bytes);
    }
}
