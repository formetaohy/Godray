use std::ffi::c_void;

use ash::vk::{self, Handle};
use godray_core::ObjectKind;
use godray_model::Record;
use godray_model::vulkan::present_timing::{LatencyTimingFrame, PresentTimingEvent};

use crate::layer::state;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LatencySleepModeInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub low_latency_mode: vk::Bool32,
    pub low_latency_boost: vk::Bool32,
    pub minimum_interval_us: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LatencySleepInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub signal_semaphore: vk::Semaphore,
    pub value: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SetLatencyMarkerInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub present_id: u64,
    pub marker: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LatencyTimingsFrameReportNv {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub present_id: u64,
    pub input_sample_time_us: u64,
    pub sim_start_time_us: u64,
    pub sim_end_time_us: u64,
    pub render_submit_start_time_us: u64,
    pub render_submit_end_time_us: u64,
    pub present_start_time_us: u64,
    pub present_end_time_us: u64,
    pub driver_start_time_us: u64,
    pub driver_end_time_us: u64,
    pub os_render_queue_start_time_us: u64,
    pub os_render_queue_end_time_us: u64,
    pub gpu_render_start_time_us: u64,
    pub gpu_render_end_time_us: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GetLatencyMarkerInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub timing_count: u32,
    pub p_timings: *mut LatencyTimingsFrameReportNv,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct OutOfBandQueueTypeInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub queue_type: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PresentWait2InfoKhr {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub present_id: u64,
    pub timeout: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct AntiLagPresentationInfoAmd {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub stage: i32,
    pub frame_index: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct AntiLagDataAmd {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub mode: i32,
    pub max_fps: u32,
    pub p_presentation_info: *const AntiLagPresentationInfoAmd,
}

pub type FnSetLatencySleepModeNv = unsafe extern "system" fn(
    vk::Device,
    vk::SwapchainKHR,
    *const LatencySleepModeInfoNv,
) -> vk::Result;
pub type FnLatencySleepNv = unsafe extern "system" fn(
    vk::Device,
    vk::SwapchainKHR,
    *const LatencySleepInfoNv,
) -> vk::Result;
pub type FnSetLatencyMarkerNv =
    unsafe extern "system" fn(vk::Device, vk::SwapchainKHR, *const SetLatencyMarkerInfoNv);
pub type FnGetLatencyTimingsNv =
    unsafe extern "system" fn(vk::Device, vk::SwapchainKHR, *mut GetLatencyMarkerInfoNv);
pub type FnQueueNotifyOutOfBandNv =
    unsafe extern "system" fn(vk::Queue, *const OutOfBandQueueTypeInfoNv);
pub type FnWaitForPresentKhr =
    unsafe extern "system" fn(vk::Device, vk::SwapchainKHR, u64, u64) -> vk::Result;
pub type FnWaitForPresent2Khr = unsafe extern "system" fn(
    vk::Device,
    vk::SwapchainKHR,
    *const PresentWait2InfoKhr,
) -> vk::Result;
pub type FnAntiLagUpdateAmd = unsafe extern "system" fn(vk::Device, *const AntiLagDataAmd);

const _: () = {
    assert!(std::mem::size_of::<LatencySleepModeInfoNv>() == 32);
    assert!(std::mem::size_of::<LatencySleepInfoNv>() == 32);
    assert!(std::mem::size_of::<SetLatencyMarkerInfoNv>() == 32);
    assert!(std::mem::size_of::<LatencyTimingsFrameReportNv>() == 128);
    assert!(std::mem::size_of::<GetLatencyMarkerInfoNv>() == 32);
    assert!(std::mem::size_of::<OutOfBandQueueTypeInfoNv>() == 24);
    assert!(std::mem::size_of::<PresentWait2InfoKhr>() == 32);
    assert!(std::mem::size_of::<AntiLagPresentationInfoAmd>() == 32);
    assert!(std::mem::size_of::<AntiLagDataAmd>() == 32);
};

fn swapchain_id(swapchain: vk::SwapchainKHR) -> godray_core::ObjectId {
    state::object_id_or_none(ObjectKind::Swapchain, swapchain.as_raw() as usize)
}

fn semaphore_id(semaphore: vk::Semaphore) -> godray_core::ObjectId {
    state::object_id_or_none(ObjectKind::Semaphore, semaphore.as_raw() as usize)
}

fn queue_id(queue: vk::Queue) -> u32 {
    state::tables()
        .registry_read()
        .queues
        .get(&(queue.as_raw() as usize))
        .map(|entry| entry.info.id)
        .unwrap_or(0)
}

fn push(event: PresentTimingEvent) {
    if !state::tables().capturing() {
        return;
    }
    state::tables().push_meta_record(Record::PresentTiming(event));
}

pub unsafe extern "system" fn set_latency_sleep_mode(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    info: *const LatencySleepModeInfoNv,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) =
        state::next_function(next.set_latency_sleep_mode_nv, "vkSetLatencySleepModeNV")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(device, swapchain, info) };
    if state::tables().capturing() && !info.is_null() {
        let info = unsafe { &*info };
        push(PresentTimingEvent::LatencySleepMode {
            swapchain: swapchain_id(swapchain),
            low_latency_mode: info.low_latency_mode != 0,
            low_latency_boost: info.low_latency_boost != 0,
            minimum_interval_us: info.minimum_interval_us,
        });
    }
    result
}

pub unsafe extern "system" fn latency_sleep(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    info: *const LatencySleepInfoNv,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) = state::next_function(next.latency_sleep_nv, "vkLatencySleepNV") else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(device, swapchain, info) };
    if state::tables().capturing() && !info.is_null() {
        let info = unsafe { &*info };
        push(PresentTimingEvent::LatencySleep {
            swapchain: swapchain_id(swapchain),
            semaphore: semaphore_id(info.signal_semaphore),
            value: info.value,
            result: result.as_raw(),
        });
    }
    result
}

pub unsafe extern "system" fn set_latency_marker(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    info: *const SetLatencyMarkerInfoNv,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(call) = state::next_function(next.set_latency_marker_nv, "vkSetLatencyMarkerNV")
    else {
        return;
    };
    unsafe { call(device, swapchain, info) };
    if state::tables().capturing() && !info.is_null() {
        let info = unsafe { &*info };
        push(PresentTimingEvent::LatencyMarker {
            swapchain: swapchain_id(swapchain),
            present_id: info.present_id,
            marker: info.marker,
        });
    }
}

pub unsafe extern "system" fn get_latency_timings(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    info: *mut GetLatencyMarkerInfoNv,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(call) = state::next_function(next.get_latency_timings_nv, "vkGetLatencyTimingsNV")
    else {
        return;
    };
    unsafe { call(device, swapchain, info) };
    if !state::tables().capturing() || info.is_null() {
        return;
    }
    let info = unsafe { &*info };
    let queried = !info.p_timings.is_null();
    let count = info.timing_count;
    let mut timings = Vec::new();
    if queried && count != 0 {
        let entries = unsafe { std::slice::from_raw_parts(info.p_timings, count as usize) };
        timings.reserve(entries.len());
        for entry in entries {
            timings.push(LatencyTimingFrame {
                present_id: entry.present_id,
                input_sample_time_us: entry.input_sample_time_us,
                sim_start_time_us: entry.sim_start_time_us,
                sim_end_time_us: entry.sim_end_time_us,
                render_submit_start_time_us: entry.render_submit_start_time_us,
                render_submit_end_time_us: entry.render_submit_end_time_us,
                present_start_time_us: entry.present_start_time_us,
                present_end_time_us: entry.present_end_time_us,
                driver_start_time_us: entry.driver_start_time_us,
                driver_end_time_us: entry.driver_end_time_us,
                os_render_queue_start_time_us: entry.os_render_queue_start_time_us,
                os_render_queue_end_time_us: entry.os_render_queue_end_time_us,
                gpu_render_start_time_us: entry.gpu_render_start_time_us,
                gpu_render_end_time_us: entry.gpu_render_end_time_us,
            });
        }
    }
    push(PresentTimingEvent::LatencyTimings {
        swapchain: swapchain_id(swapchain),
        queried,
        count,
        timings,
    });
}

pub unsafe extern "system" fn queue_notify_out_of_band(
    queue: vk::Queue,
    info: *const OutOfBandQueueTypeInfoNv,
) {
    let Some(next) = state::queue_next(queue) else {
        return;
    };
    let Some(call) =
        state::next_function(next.queue_notify_out_of_band_nv, "vkQueueNotifyOutOfBandNV")
    else {
        return;
    };
    unsafe { call(queue, info) };
    if state::tables().capturing() && !info.is_null() {
        let info = unsafe { &*info };
        push(PresentTimingEvent::OutOfBandQueue {
            queue: queue_id(queue),
            queue_type: info.queue_type,
        });
    }
}

pub unsafe extern "system" fn wait_for_present(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    present_id: u64,
    timeout: u64,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) = state::next_function(next.wait_for_present_khr, "vkWaitForPresentKHR") else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(device, swapchain, present_id, timeout) };
    if state::tables().capturing() {
        push(PresentTimingEvent::PresentWait {
            swapchain: swapchain_id(swapchain),
            present_id,
            timeout,
            result: result.as_raw(),
        });
    }
    result
}

pub unsafe extern "system" fn wait_for_present2(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    info: *const PresentWait2InfoKhr,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(call) = state::next_function(next.wait_for_present2_khr, "vkWaitForPresent2KHR")
    else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { call(device, swapchain, info) };
    if state::tables().capturing() && !info.is_null() {
        let info = unsafe { &*info };
        push(PresentTimingEvent::PresentWait2 {
            swapchain: swapchain_id(swapchain),
            present_id: info.present_id,
            timeout: info.timeout,
            result: result.as_raw(),
        });
    }
    result
}

pub unsafe extern "system" fn anti_lag_update(device: vk::Device, data: *const AntiLagDataAmd) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(call) = state::next_function(next.anti_lag_update_amd, "vkAntiLagUpdateAMD") else {
        return;
    };
    unsafe { call(device, data) };
    if !state::tables().capturing() || data.is_null() {
        return;
    }
    let data = unsafe { &*data };
    let presentation = if data.p_presentation_info.is_null() {
        None
    } else {
        let info = unsafe { &*data.p_presentation_info };
        Some((info.stage as u32, info.frame_index))
    };
    push(PresentTimingEvent::AntiLag {
        mode: data.mode as u32,
        max_fps: data.max_fps,
        stage: presentation.map(|entry| entry.0),
        frame_index: presentation.map_or(0, |entry| entry.1),
    });
}
