use std::collections::BTreeSet;

use ash::vk::{self, Handle};
use godray_core::ObjectKind;
use godray_model::vulkan::{Present, PresentSwapchain, SemaphoreSignal};

use crate::layer::frame::SubmitCapture;
use crate::layer::state::{self, tables};

fn semaphore_signal_with_device(
    semaphore: vk::Semaphore,
    value: u64,
    stage_mask: u64,
    device_index: u32,
) -> SemaphoreSignal {
    SemaphoreSignal {
        semaphore: state::resolve_semaphore_alias(state::object_id_or_none(
            ObjectKind::Semaphore,
            semaphore.as_raw() as usize,
        )),
        value,
        stage_mask,
        device_index,
    }
}

fn binary_signals(
    count: u32,
    semaphores: *const vk::Semaphore,
    values: &[u64],
    stage_masks: &[u64],
    device_indices: &[u32],
) -> Vec<SemaphoreSignal> {
    if semaphores.is_null() || count == 0 {
        return Vec::new();
    }
    let handles = unsafe { std::slice::from_raw_parts(semaphores, count as usize) }.to_vec();
    handles
        .into_iter()
        .enumerate()
        .map(|(index, semaphore)| {
            let value = values.get(index).copied().unwrap_or(0);
            let stage_mask = stage_masks.get(index).copied().unwrap_or(0);
            let device_index = device_indices.get(index).copied().unwrap_or(0);
            semaphore_signal_with_device(semaphore, value, stage_mask, device_index)
        })
        .collect()
}

fn u32_array(pointer: *const u32, count: u32) -> Vec<u32> {
    if pointer.is_null() || count == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(pointer, count as usize) }.to_vec()
}

struct TimelineValues {
    waits: Vec<u64>,
    signals: Vec<u64>,
}

fn timeline_values(submit: &vk::SubmitInfo<'_>) -> TimelineValues {
    let pointer = unsafe {
        crate::layer::ffi::chain_find::<vk::TimelineSemaphoreSubmitInfo<'_>>(
            submit.p_next,
            vk::StructureType::TIMELINE_SEMAPHORE_SUBMIT_INFO.as_raw(),
        )
    };
    let Some(pointer) = pointer else {
        return TimelineValues {
            waits: Vec::new(),
            signals: Vec::new(),
        };
    };
    let info = unsafe { &*pointer };
    let waits = collect_u64(
        info.p_wait_semaphore_values,
        info.wait_semaphore_value_count,
    );
    let signals = collect_u64(
        info.p_signal_semaphore_values,
        info.signal_semaphore_value_count,
    );
    TimelineValues { waits, signals }
}

fn collect_u64(values: *const u64, count: u32) -> Vec<u64> {
    if values.is_null() || count == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(values, count as usize) }.to_vec()
}

fn frame_boundary(p_next: *const std::ffi::c_void) -> Option<godray_model::vulkan::FrameBoundary> {
    let pointer = unsafe {
        crate::layer::ffi::chain_find::<vk::FrameBoundaryEXT<'_>>(
            p_next,
            vk::StructureType::FRAME_BOUNDARY_EXT.as_raw(),
        )
    }?;
    let info = unsafe { &*pointer };
    let images = if info.p_images.is_null() || info.image_count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(info.p_images, info.image_count as usize) }
            .iter()
            .map(|image| state::object_id_or_none(ObjectKind::Image, image.as_raw() as usize))
            .collect()
    };
    let buffers = if info.p_buffers.is_null() || info.buffer_count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(info.p_buffers, info.buffer_count as usize) }
            .iter()
            .map(|buffer| state::object_id_or_none(ObjectKind::Buffer, buffer.as_raw() as usize))
            .collect()
    };
    let tag = if info.p_tag.is_null() || info.tag_size == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(info.p_tag.cast::<u8>(), info.tag_size) }.to_vec()
    };
    Some(godray_model::vulkan::FrameBoundary {
        flags: info.flags.as_raw(),
        frame_id: info.frame_id,
        images,
        buffers,
        tag_name: info.tag_name,
        tag,
    })
}

fn wait_stage_masks(submit: &vk::SubmitInfo<'_>) -> Vec<u64> {
    if submit.p_wait_dst_stage_mask.is_null() || submit.wait_semaphore_count == 0 {
        return Vec::new();
    }
    unsafe {
        std::slice::from_raw_parts(
            submit.p_wait_dst_stage_mask,
            submit.wait_semaphore_count as usize,
        )
    }
    .iter()
    .map(|mask| u64::from(mask.as_raw()))
    .collect()
}

fn scan_submit_captures(
    submits: &[vk::SubmitInfo<'_>],
    kind: godray_model::vulkan::SubmissionKind,
) -> Vec<SubmitCapture> {
    let mut captures = Vec::with_capacity(submits.len());
    for submit in submits {
        let command_buffers = if submit.p_command_buffers.is_null() {
            Vec::new()
        } else {
            unsafe {
                std::slice::from_raw_parts(
                    submit.p_command_buffers,
                    submit.command_buffer_count as usize,
                )
            }
            .to_vec()
        };
        let group = unsafe {
            crate::layer::ffi::chain_find::<vk::DeviceGroupSubmitInfo<'_>>(
                submit.p_next,
                vk::StructureType::DEVICE_GROUP_SUBMIT_INFO.as_raw(),
            )
        };
        let wait_device_indices = group
            .map(|pointer| {
                let info = unsafe { &*pointer };
                u32_array(
                    info.p_wait_semaphore_device_indices,
                    info.wait_semaphore_count,
                )
            })
            .unwrap_or_default();
        let command_buffer_device_masks = group
            .map(|pointer| {
                let info = unsafe { &*pointer };
                u32_array(
                    info.p_command_buffer_device_masks,
                    info.command_buffer_count,
                )
            })
            .unwrap_or_default();
        let signal_device_indices = group
            .map(|pointer| {
                let info = unsafe { &*pointer };
                u32_array(
                    info.p_signal_semaphore_device_indices,
                    info.signal_semaphore_count,
                )
            })
            .unwrap_or_default();
        let mut recordings = Vec::with_capacity(command_buffers.len());
        let mut command_buffer_masks = Vec::with_capacity(command_buffers.len());
        for (index, command_buffer) in command_buffers.into_iter().enumerate() {
            match crate::layer::frame::recording_of_shared(command_buffer) {
                Some(recording) => {
                    recordings.push(recording);
                    command_buffer_masks
                        .push(command_buffer_device_masks.get(index).copied().unwrap_or(1));
                }
                None => state::warning_now(
                    "capture submitted a command buffer that was never recorded".to_owned(),
                ),
            }
        }
        let perf = unsafe {
            crate::layer::ffi::chain_find::<vk::PerformanceQuerySubmitInfoKHR<'_>>(
                submit.p_next,
                vk::StructureType::PERFORMANCE_QUERY_SUBMIT_INFO_KHR.as_raw(),
            )
        };
        let counter_pass_index = perf.map(|pointer| unsafe { (*pointer).counter_pass_index });
        let timeline = timeline_values(submit);
        let waits = binary_signals(
            submit.wait_semaphore_count,
            submit.p_wait_semaphores,
            &timeline.waits,
            &wait_stage_masks(submit),
            &wait_device_indices,
        );
        let signals = binary_signals(
            submit.signal_semaphore_count,
            submit.p_signal_semaphores,
            &timeline.signals,
            &[],
            &signal_device_indices,
        );
        captures.push(SubmitCapture {
            recordings,
            command_buffer_masks,
            waits,
            signals,
            kind,
            counter_pass_index,
            frame_boundary: frame_boundary(submit.p_next),
        });
    }
    captures
}

fn scan_semaphore_captures(submits: &[vk::SubmitInfo2<'_>]) -> Vec<SubmitCapture> {
    let mut captures = Vec::with_capacity(submits.len());
    for submit in submits {
        let perf = unsafe {
            crate::layer::ffi::chain_find::<vk::PerformanceQuerySubmitInfoKHR<'_>>(
                submit.p_next,
                vk::StructureType::PERFORMANCE_QUERY_SUBMIT_INFO_KHR.as_raw(),
            )
        };
        let counter_pass_index = perf.map(|pointer| unsafe { (*pointer).counter_pass_index });
        let mut recordings = Vec::new();
        let mut command_buffer_masks = Vec::new();
        if !submit.p_command_buffer_infos.is_null() {
            let infos = unsafe {
                std::slice::from_raw_parts(
                    submit.p_command_buffer_infos,
                    submit.command_buffer_info_count as usize,
                )
            };
            for info in infos {
                if info.command_buffer.is_null() {
                    continue;
                }
                match crate::layer::frame::recording_of_shared(info.command_buffer) {
                    Some(recording) => {
                        recordings.push(recording);
                        command_buffer_masks.push(info.device_mask);
                    }
                    None => state::warning_now(
                        "capture submitted a command buffer that was never recorded".to_owned(),
                    ),
                }
            }
        }
        let waits = semaphore_submits(
            submit.wait_semaphore_info_count,
            submit.p_wait_semaphore_infos,
        );
        let signals = semaphore_submits(
            submit.signal_semaphore_info_count,
            submit.p_signal_semaphore_infos,
        );
        captures.push(SubmitCapture {
            recordings,
            command_buffer_masks,
            waits,
            signals,
            kind: godray_model::vulkan::SubmissionKind::Submit2,
            counter_pass_index,
            frame_boundary: frame_boundary(submit.p_next),
        });
    }
    captures
}

pub fn drain_queues(waits: Vec<(vk::Queue, crate::layer::ffi::FnQueueWaitIdle)>) -> Vec<String> {
    let mut warnings = Vec::new();
    for (queue, wait) in waits {
        let result = unsafe {
            let _call = crate::layer::gate::driver().enter(queue);
            wait(queue)
        };
        if result != vk::Result::SUCCESS {
            warnings.push(format!(
                "content snapshot could not drain vk queue 0x{:x}: {result:?}",
                queue.as_raw()
            ));
        }
    }
    warnings
}

fn drain_indirect_devices(scans: &[crate::layer::indirect::IndirectScan], trigger: vk::Queue) {
    if scans.iter().all(|scan| scan.dispatches.is_empty()) {
        return;
    }
    let devices: BTreeSet<usize> = scans
        .iter()
        .flat_map(|scan| scan.dispatches.iter())
        .filter_map(|(_, slice)| crate::layer::indirect::device_of_slice(slice))
        .collect();
    if devices.is_empty() {
        return;
    }
    let triggers: BTreeSet<usize> = devices
        .iter()
        .flat_map(|device| crate::layer::indirect::queues_of_device(*device))
        .map(|handle| handle.as_raw() as usize)
        .collect();
    let waits: Vec<(vk::Queue, crate::layer::ffi::FnQueueWaitIdle)> =
        state::take_drain_waits(&triggers)
            .into_iter()
            .filter(|(queue, _)| !state::queue_timeline_active(*queue))
            .collect();
    for message in drain_queues(waits) {
        state::warning_now(message);
    }
    let _ = trigger;
}

fn read_queries(job: &crate::layer::readback::CaptureJob, warnings: &mut Vec<String>) {
    if job.queries.is_empty() {
        return;
    }
    let mut planned = Vec::new();
    {
        let mut layer = state::layer();
        if !layer.capturing() {
            return;
        }
        for request in &job.queries {
            planned.push((*request, layer.reserve_sequence()));
        }
    }
    let mut results = Vec::new();
    for (request, sequence) in planned {
        let device = tables()
            .registry_read()
            .devices
            .get(&request.device())
            .map(|data| std::sync::Arc::clone(&data.ash));
        let Some(device) = device else {
            warnings.push(format!(
                "query pool #{} belongs to a vk device that is gone, so its results were not read at the frame boundary",
                request.pool().raw()
            ));
            continue;
        };
        match crate::layer::query::read(&device, &request, job.frame_index, sequence) {
            Ok(result) => results.push(result),
            Err(message) => warnings.push(message),
        }
    }
    if results.is_empty() {
        return;
    }
    let mut layer = state::layer();
    for result in results {
        layer.record(godray_model::Record::QueryResult(result));
    }
}

pub fn ordered_stage(
    job: Option<crate::layer::readback::CaptureJob>,
) -> (
    Option<u64>,
    Vec<crate::layer::timelines::SemaphoreReplacement>,
) {
    let Some(mut job) = job else {
        return (None, Vec::new());
    };
    let triggers: BTreeSet<usize> = job
        .snapshots
        .iter()
        .map(|snapshot| snapshot.queue.as_raw() as usize)
        .collect();
    let started = std::time::Instant::now();
    let mut warnings = state::drain_activation(&triggers);
    let waits = state::take_drain_waits(&triggers);
    let waits: Vec<(vk::Queue, crate::layer::ffi::FnQueueWaitIdle)> = waits
        .into_iter()
        .filter(|(queue, _)| !state::queue_timeline_active(*queue))
        .collect();
    warnings.append(&mut drain_queues(waits));
    state::account_drain(started.elapsed());
    read_queries(&job, &mut warnings);
    warnings.extend(crate::layer::instance::discover(&mut job));
    warnings.extend(crate::layer::dgctarget::discover(&mut job));
    let staged = crate::layer::readback::readback().stage_job(job, warnings);
    let Some((sequence, replacements)) = staged else {
        return (None, Vec::new());
    };
    (Some(sequence), replacements)
}

pub fn gate_readbacks(queue: vk::Queue) {
    if state::queue_timeline_active(queue) {
        return;
    }
    let controls =
        { crate::layer::readback::readback().blocking_readbacks(queue.as_raw() as usize) };
    if controls.is_empty() {
        return;
    }
    let started = std::time::Instant::now();
    for control in controls {
        control.wait_signaled();
    }
    state::account_gate(started.elapsed());
}

fn discard_staged(staged: Option<u64>) {
    if let Some(sequence) = staged {
        crate::layer::readback::readback().discard(sequence);
        crate::layer::dirty::clear_full_start();
    }
}

pub enum SubmitSlice<'a> {
    Legacy(&'a [vk::SubmitInfo<'a>]),
    Extended(&'a [vk::SubmitInfo2<'a>]),
}

pub struct SubmitEntry {
    pub legacy: crate::layer::ffi::FnQueueSubmit,
    pub extended: Option<crate::layer::ffi::FnQueueSubmit2>,
}

impl SubmitSlice<'_> {
    fn len(&self) -> u32 {
        match self {
            SubmitSlice::Legacy(submits) => submits.len() as u32,
            SubmitSlice::Extended(submits) => submits.len() as u32,
        }
    }
}

fn plain_submit(
    entry: &SubmitEntry,
    queue: vk::Queue,
    submits: &SubmitSlice<'_>,
    fence: vk::Fence,
    replacements: &[crate::layer::timelines::SemaphoreReplacement],
) -> vk::Result {
    let _call = crate::layer::gate::driver().enter(queue);
    match submits {
        SubmitSlice::Legacy(submits) => {
            if replacements.is_empty() {
                return unsafe {
                    (entry.legacy)(queue, submits.len() as u32, submits.as_ptr(), fence)
                };
            }
            let mut infos: Vec<vk::SubmitInfo<'_>> = submits.to_vec();
            let mut storage: Vec<Option<Vec<vk::Semaphore>>> = Vec::with_capacity(infos.len());
            for info in &infos {
                if info.wait_semaphore_count == 0 || info.p_wait_semaphores.is_null() {
                    storage.push(None);
                    continue;
                }
                let waits = unsafe {
                    std::slice::from_raw_parts(
                        info.p_wait_semaphores,
                        info.wait_semaphore_count as usize,
                    )
                };
                storage.push(Some(
                    waits
                        .iter()
                        .map(|semaphore| {
                            crate::layer::timelines::replacement_semaphore(*semaphore, replacements)
                        })
                        .collect(),
                ));
            }
            for (index, mapped) in storage.iter().enumerate() {
                if let Some(mapped) = mapped {
                    infos[index].p_wait_semaphores = mapped.as_ptr();
                }
            }
            unsafe { (entry.legacy)(queue, infos.len() as u32, infos.as_ptr(), fence) }
        }
        SubmitSlice::Extended(submits) => {
            let Some(extended) = entry.extended else {
                return vk::Result::ERROR_INITIALIZATION_FAILED;
            };
            if replacements.is_empty() {
                return unsafe { extended(queue, submits.len() as u32, submits.as_ptr(), fence) };
            }
            let mut infos: Vec<vk::SubmitInfo2<'_>> = submits.to_vec();
            let mut storage: Vec<Option<Vec<vk::SemaphoreSubmitInfo<'static>>>> =
                Vec::with_capacity(infos.len());
            for info in &infos {
                if info.wait_semaphore_info_count == 0 || info.p_wait_semaphore_infos.is_null() {
                    storage.push(None);
                    continue;
                }
                let waits = unsafe {
                    std::slice::from_raw_parts(
                        info.p_wait_semaphore_infos,
                        info.wait_semaphore_info_count as usize,
                    )
                };
                storage.push(Some(
                    waits
                        .iter()
                        .map(|entry| {
                            let mut mapped = *entry;
                            mapped.semaphore = crate::layer::timelines::replacement_semaphore(
                                mapped.semaphore,
                                replacements,
                            );
                            unsafe {
                                std::mem::transmute::<
                                    vk::SemaphoreSubmitInfo<'_>,
                                    vk::SemaphoreSubmitInfo<'static>,
                                >(mapped)
                            }
                        })
                        .collect(),
                ));
            }
            for (index, mapped) in storage.iter().enumerate() {
                if let Some(mapped) = mapped {
                    infos[index].p_wait_semaphore_infos = mapped.as_ptr();
                }
            }
            unsafe { extended(queue, infos.len() as u32, infos.as_ptr(), fence) }
        }
    }
}

fn sibling_copy_waits(device: usize, queue: vk::Queue) -> Vec<(vk::Semaphore, u64)> {
    let mut waits = Vec::new();
    for (handle, sync) in state::device_queue_syncs(device) {
        if handle == queue.as_raw() as usize {
            continue;
        }
        let water = sync.copies.high_water();
        if water > 0 {
            waits.push((sync.copies.semaphore, water));
        }
    }
    waits
}

fn sibling_work_waits(device: usize, queue: vk::Queue) -> Vec<(vk::Semaphore, u64)> {
    let mut waits = Vec::new();
    for (handle, sync) in state::device_queue_syncs(device) {
        if handle == queue.as_raw() as usize {
            continue;
        }
        let water = sync.work.high_water();
        if water > 0 {
            waits.push((sync.work.semaphore, water));
        }
    }
    waits
}

pub fn submit_copy_command_buffers(
    device: &ash::Device,
    queue: vk::Queue,
    command_buffers: &[vk::CommandBuffer],
    fence: vk::Fence,
    binary_waits: &[vk::Semaphore],
    binary_signals: &[vk::Semaphore],
) -> Result<(), vk::Result> {
    let _serial = crate::layer::timelines::serialize_submission();
    let timeline = state::queue_timeline_sync(queue)
        .map(|(owner, sync)| (sync, sibling_work_waits(owner, queue)));
    match &timeline {
        Some((sync, waits)) => {
            let _call = crate::layer::gate::driver().enter(queue);
            let value = _serial.allocate(&sync.copies);
            let mut wait_semaphores: Vec<vk::Semaphore> =
                waits.iter().map(|(semaphore, _)| *semaphore).collect();
            let mut wait_masks: Vec<vk::PipelineStageFlags> = waits
                .iter()
                .map(|_| vk::PipelineStageFlags::ALL_COMMANDS)
                .collect();
            let mut wait_values: Vec<u64> = waits.iter().map(|(_, value)| *value).collect();
            for semaphore in binary_waits {
                wait_semaphores.push(*semaphore);
                wait_masks.push(vk::PipelineStageFlags::ALL_COMMANDS);
                wait_values.push(0);
            }
            let mut signal_semaphores: Vec<vk::Semaphore> = vec![sync.copies.semaphore];
            let mut signal_values: Vec<u64> = vec![value];
            for semaphore in binary_signals {
                signal_semaphores.push(*semaphore);
                signal_values.push(0);
            }
            let mut timeline = vk::TimelineSemaphoreSubmitInfo::default()
                .wait_semaphore_values(&wait_values)
                .signal_semaphore_values(&signal_values);
            let info = vk::SubmitInfo::default()
                .command_buffers(command_buffers)
                .wait_semaphores(&wait_semaphores)
                .wait_dst_stage_mask(&wait_masks)
                .signal_semaphores(&signal_semaphores)
                .push_next(&mut timeline);
            unsafe { device.queue_submit(queue, &[info], fence) }
        }
        None => {
            let wait_masks = vec![vk::PipelineStageFlags::ALL_COMMANDS; binary_waits.len()];
            let info = vk::SubmitInfo::default()
                .command_buffers(command_buffers)
                .wait_semaphores(binary_waits)
                .wait_dst_stage_mask(&wait_masks)
                .signal_semaphores(binary_signals);
            let _call = crate::layer::gate::driver().enter(queue);
            unsafe { device.queue_submit(queue, &[info], fence) }
        }
    }
}

fn injected_submit(
    entry: &SubmitEntry,
    queue: vk::Queue,
    device: usize,
    sync: &crate::layer::timelines::QueueSync,
    submits: &SubmitSlice<'_>,
    fence: vk::Fence,
    replacements: &[crate::layer::timelines::SemaphoreReplacement],
) -> Option<vk::Result> {
    let _serial = crate::layer::timelines::serialize_submission();
    let waits = sibling_copy_waits(device, queue);
    let _call = crate::layer::gate::driver().enter(queue);
    match submits {
        SubmitSlice::Legacy(slice) => {
            if !crate::layer::timelines::InjectedSubmits::valid(slice) {
                return None;
            }
            let value = _serial.allocate(&sync.work);
            let built = crate::layer::timelines::InjectedSubmits::build(
                slice,
                &waits,
                Some((sync.work.semaphore, value)),
                replacements,
            )
            .expect("godray validated submit chains before injection");
            Some(unsafe {
                (entry.legacy)(
                    queue,
                    built.infos().len() as u32,
                    built.infos().as_ptr(),
                    fence,
                )
            })
        }
        SubmitSlice::Extended(slice) => {
            let extended = entry.extended?;
            let value = _serial.allocate(&sync.work);
            let built = crate::layer::timelines::InjectedSubmits2::build(
                slice,
                &waits,
                Some((sync.work.semaphore, value)),
                replacements,
            );
            Some(unsafe {
                extended(
                    queue,
                    built.infos().len() as u32,
                    built.infos().as_ptr(),
                    fence,
                )
            })
        }
    }
}

unsafe fn submit_impl(
    queue: vk::Queue,
    captures: Vec<SubmitCapture>,
    submits: SubmitSlice<'_>,
    entry: SubmitEntry,
    fence: vk::Fence,
) -> vk::Result {
    let submit_count = submits.len();
    let mut scan = crate::layer::scan::scan_submit(&captures);
    state::note_dirty_queue(queue);
    gate_readbacks(queue);
    let indirect = crate::layer::scan::scans_of(&mut scan);
    drain_indirect_devices(&indirect, queue);
    let reads = crate::layer::indirect::read_structs(indirect, queue);
    let resolved = crate::layer::scan::resolve_indirect(reads);
    let mut memory_writes = Vec::new();
    for entry in &resolved {
        for resource in &entry.memory_resources {
            scan.resources.insert(*resource);
        }
        memory_writes.extend(entry.memory_writes.iter().copied());
    }
    let order = crate::layer::order::submission_order();
    let mut plan = {
        let mut layer = state::layer();
        layer.plan_submit(queue, &captures, scan, resolved)
    };
    let job = plan.take_job();
    drop(order);
    let (staged, replacements) = ordered_stage(job);
    if !memory_writes.is_empty() {
        crate::layer::dirty::note_writes_batch(&memory_writes);
    }
    let sync = state::queue_timeline_sync(queue);
    let result = match sync {
        Some((device, sync)) => {
            match injected_submit(&entry, queue, device, &sync, &submits, fence, &replacements) {
                Some(result) => result,
                None => {
                    state::downgrade_device_sync(device);
                    for control in crate::layer::readback::readback()
                        .blocking_readbacks(queue.as_raw() as usize)
                    {
                        control.wait_signaled();
                    }
                    plain_submit(&entry, queue, &submits, fence, &replacements)
                }
            }
        }
        None => plain_submit(&entry, queue, &submits, fence, &replacements),
    };
    if result != vk::Result::SUCCESS {
        discard_staged(staged);
        state::layer().blocker(format!(
            "vkQueueSubmit returned {result:?} while capture was recording, so the frame's submission stream is incomplete and replay refuses this capture"
        ));
        if result == vk::Result::ERROR_DEVICE_LOST {
            crate::layer::fault::device_lost("vkQueueSubmit", result);
        }
        return result;
    }
    let _order = crate::layer::order::submission_order();
    let fence_id = crate::layer::state::object_id_of(ObjectKind::Fence, fence.as_raw() as usize);
    {
        let mut layer = state::layer();
        layer.record_submit(&mut plan, captures, fence_id);
    }
    crate::layer::hostpointer::note_fence_queue(fence_id, queue.as_raw() as usize);
    let _ = submit_count;
    result
}

pub unsafe extern "system" fn submit(
    queue: vk::Queue,
    submit_count: u32,
    submits: *const vk::SubmitInfo<'_>,
    fence: vk::Fence,
) -> vk::Result {
    let Some(next) = state::queue_next(queue) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    if submits.is_null() || submit_count == 0 {
        return unsafe { (next.queue_submit)(queue, submit_count, submits, fence) };
    }
    let _stage = crate::layer::order::stage_gate();
    let Some(ticket) = state::begin_submission() else {
        {
            let _order = crate::layer::order::submission_order();
            let mut layer = state::layer();
            layer.dispose_faulted();
            layer.scan_watches();
        }
        let result = unsafe { (next.queue_submit)(queue, submit_count, submits, fence) };
        if result == vk::Result::ERROR_DEVICE_LOST {
            crate::layer::fault::device_lost("vkQueueSubmit", result);
        }
        return result;
    };
    let submits = unsafe { std::slice::from_raw_parts(submits, submit_count as usize) };
    {
        let _order = crate::layer::order::submission_order();
        state::layer().scan_watches();
    }
    let captures = scan_submit_captures(submits, godray_model::vulkan::SubmissionKind::Submit);
    let result = unsafe {
        submit_impl(
            queue,
            captures,
            SubmitSlice::Legacy(submits),
            SubmitEntry {
                legacy: next.queue_submit,
                extended: None,
            },
            fence,
        )
    };
    drop(ticket);
    result
}

pub unsafe extern "system" fn submit2(
    queue: vk::Queue,
    submit_count: u32,
    submits: *const vk::SubmitInfo2<'_>,
    fence: vk::Fence,
) -> vk::Result {
    let Some(next) = state::queue_next(queue) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(next_submit) = next.queue_submit2 else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    if submits.is_null() || submit_count == 0 {
        return unsafe { next_submit(queue, submit_count, submits, fence) };
    }
    let _stage = crate::layer::order::stage_gate();
    let Some(ticket) = state::begin_submission() else {
        {
            let _order = crate::layer::order::submission_order();
            let mut layer = state::layer();
            layer.dispose_faulted();
            layer.scan_watches();
        }
        let result = unsafe { next_submit(queue, submit_count, submits, fence) };
        if result == vk::Result::ERROR_DEVICE_LOST {
            crate::layer::fault::device_lost("vkQueueSubmit2", result);
        }
        return result;
    };
    let submits = unsafe { std::slice::from_raw_parts(submits, submit_count as usize) };
    {
        let _order = crate::layer::order::submission_order();
        state::layer().scan_watches();
    }
    let captures = scan_semaphore_captures(submits);
    let result = unsafe {
        submit_impl(
            queue,
            captures,
            SubmitSlice::Extended(submits),
            SubmitEntry {
                legacy: next.queue_submit,
                extended: next.queue_submit2,
            },
            fence,
        )
    };
    drop(ticket);
    result
}

fn sparse_memory_binds(
    count: u32,
    binds: *const vk::SparseMemoryBind,
) -> Vec<godray_model::vulkan::SparseMemoryBind> {
    if binds.is_null() || count == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(binds, count as usize) }
        .iter()
        .map(|bind| godray_model::vulkan::SparseMemoryBind {
            resource_offset: bind.resource_offset,
            size: bind.size,
            memory: if bind.memory.is_null() {
                None
            } else {
                Some(state::object_id_or_none(
                    ObjectKind::Memory,
                    bind.memory.as_raw() as usize,
                ))
            },
            memory_offset: bind.memory_offset,
        })
        .collect()
}

fn sparse_batch(
    kind: ObjectKind,
    binds: *const vk::SparseBufferMemoryBindInfo<'_>,
    count: u32,
) -> Vec<godray_model::vulkan::SparseBindBatch> {
    if binds.is_null() || count == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(binds, count as usize) }
        .iter()
        .map(|batch| godray_model::vulkan::SparseBindBatch {
            resource: state::object_id_or_none(kind, batch.buffer.as_raw() as usize),
            binds: sparse_memory_binds(batch.bind_count, batch.p_binds),
        })
        .collect()
}

fn sparse_opaque_batch(
    binds: *const vk::SparseImageOpaqueMemoryBindInfo<'_>,
    count: u32,
) -> Vec<godray_model::vulkan::SparseBindBatch> {
    if binds.is_null() || count == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(binds, count as usize) }
        .iter()
        .map(|batch| godray_model::vulkan::SparseBindBatch {
            resource: state::object_id_or_none(kind_of_image(), batch.image.as_raw() as usize),
            binds: sparse_memory_binds(batch.bind_count, batch.p_binds),
        })
        .collect()
}

fn sparse_image_batch(
    binds: *const vk::SparseImageMemoryBindInfo<'_>,
    count: u32,
) -> Vec<godray_model::vulkan::SparseImageBatch> {
    if binds.is_null() || count == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(binds, count as usize) }
        .iter()
        .map(|batch| {
            let binds = if batch.p_binds.is_null() {
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(batch.p_binds, batch.bind_count as usize) }
                    .iter()
                    .map(|bind| godray_model::vulkan::SparseImageBind {
                        aspect: bind.subresource.aspect_mask.as_raw(),
                        mip_level: bind.subresource.mip_level,
                        array_layer: bind.subresource.array_layer,
                        offset: [bind.offset.x, bind.offset.y, bind.offset.z],
                        extent: [bind.extent.width, bind.extent.height, bind.extent.depth],
                        memory: if bind.memory.is_null() {
                            None
                        } else {
                            Some(state::object_id_or_none(
                                ObjectKind::Memory,
                                bind.memory.as_raw() as usize,
                            ))
                        },
                        memory_offset: bind.memory_offset,
                        metadata: bind.flags.contains(vk::SparseMemoryBindFlags::METADATA),
                    })
                    .collect()
            };
            godray_model::vulkan::SparseImageBatch {
                resource: state::object_id_or_none(kind_of_image(), batch.image.as_raw() as usize),
                binds,
            }
        })
        .collect()
}

fn kind_of_image() -> ObjectKind {
    ObjectKind::Image
}

pub unsafe extern "system" fn bind_sparse(
    queue: vk::Queue,
    bind_count: u32,
    bind_info: *const vk::BindSparseInfo<'_>,
    fence: vk::Fence,
) -> vk::Result {
    let Some(next) = state::queue_next(queue) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let _stage = crate::layer::order::stage_gate();
    let capturing = state::tables().capturing() && !bind_info.is_null() && bind_count != 0;
    let records = if capturing {
        let infos = unsafe { std::slice::from_raw_parts(bind_info, bind_count as usize) };
        let mut batch_records = Vec::with_capacity(infos.len());
        for info in infos {
            let (resource_device_index, memory_device_index) = unsafe {
                crate::layer::ffi::chain_find::<vk::DeviceGroupBindSparseInfo<'_>>(
                    info.p_next,
                    vk::StructureType::DEVICE_GROUP_BIND_SPARSE_INFO.as_raw(),
                )
            }
            .map(|pointer| {
                let group = unsafe { &*pointer };
                (group.resource_device_index, group.memory_device_index)
            })
            .unwrap_or((0, 0));
            let timeline = sparse_timeline_values(info);
            let buffers = sparse_batch(
                ObjectKind::Buffer,
                info.p_buffer_binds,
                info.buffer_bind_count,
            );
            let opaque_images =
                sparse_opaque_batch(info.p_image_opaque_binds, info.image_opaque_bind_count);
            let images = sparse_image_batch(info.p_image_binds, info.image_bind_count);
            let waits = binary_signals(
                info.wait_semaphore_count,
                info.p_wait_semaphores,
                &timeline.waits,
                &[],
                &[],
            );
            let signals = binary_signals(
                info.signal_semaphore_count,
                info.p_signal_semaphores,
                &timeline.signals,
                &[],
                &[],
            );
            batch_records.push((
                resource_device_index,
                memory_device_index,
                buffers,
                opaque_images,
                images,
                waits,
                signals,
                frame_boundary(info.p_next),
            ));
        }
        Some(batch_records)
    } else {
        None
    };
    gate_readbacks(queue);
    state::layer().scan_watches();
    let result = unsafe {
        let _call = crate::layer::gate::driver().enter(queue);
        (next.queue_bind_sparse)(queue, bind_count, bind_info, fence)
    };
    if result != vk::Result::SUCCESS {
        return result;
    }
    let Some(records) = records else {
        return result;
    };
    let _order = crate::layer::order::submission_order();
    let fence_id = crate::layer::state::object_id_of(ObjectKind::Fence, fence.as_raw() as usize);
    let mut layer = state::layer();
    for (
        resource_device_index,
        memory_device_index,
        buffers,
        opaque_images,
        images,
        waits,
        signals,
        frame_boundary,
    ) in records
    {
        layer.record_sparse_bind(
            queue,
            resource_device_index,
            memory_device_index,
            buffers,
            opaque_images,
            images,
            waits,
            signals,
            frame_boundary,
            fence_id,
        );
    }
    result
}

fn sparse_timeline_values(info: &vk::BindSparseInfo<'_>) -> TimelineValues {
    let pointer = unsafe {
        crate::layer::ffi::chain_find::<vk::TimelineSemaphoreSubmitInfo<'_>>(
            info.p_next,
            vk::StructureType::TIMELINE_SEMAPHORE_SUBMIT_INFO.as_raw(),
        )
    };
    let Some(pointer) = pointer else {
        return TimelineValues {
            waits: Vec::new(),
            signals: Vec::new(),
        };
    };
    let timeline = unsafe { &*pointer };
    TimelineValues {
        waits: collect_u64(
            timeline.p_wait_semaphore_values,
            timeline.wait_semaphore_value_count,
        ),
        signals: collect_u64(
            timeline.p_signal_semaphore_values,
            timeline.signal_semaphore_value_count,
        ),
    }
}

fn semaphore_submits(
    count: u32,
    infos: *const vk::SemaphoreSubmitInfo<'_>,
) -> Vec<SemaphoreSignal> {
    if infos.is_null() || count == 0 {
        return Vec::new();
    }
    let entries = unsafe { std::slice::from_raw_parts(infos, count as usize) };
    entries
        .iter()
        .filter(|info| !info.semaphore.is_null())
        .map(|info| {
            semaphore_signal_with_device(
                info.semaphore,
                info.value,
                info.stage_mask.as_raw(),
                info.device_index,
            )
        })
        .collect()
}

fn present_id(info: &vk::PresentInfoKHR<'_>) -> u64 {
    crate::layer::present_timing::present_id(info)
}

struct PresentScan {
    swapchains: Vec<PresentSwapchain>,
    waits: Vec<SemaphoreSignal>,
    device_group_mode: u32,
    frame_boundary: Option<godray_model::vulkan::FrameBoundary>,
}

fn scan_present(info: &vk::PresentInfoKHR<'_>) -> Option<PresentScan> {
    if info.p_swapchains.is_null() || info.swapchain_count == 0 {
        return None;
    }
    let swapchain_handles =
        unsafe { std::slice::from_raw_parts(info.p_swapchains, info.swapchain_count as usize) };
    let image_indices: Vec<u32> = if info.p_image_indices.is_null() {
        vec![0; info.swapchain_count as usize]
    } else {
        unsafe { std::slice::from_raw_parts(info.p_image_indices, info.swapchain_count as usize) }
            .to_vec()
    };
    let device_group = unsafe {
        crate::layer::ffi::chain_find::<vk::DeviceGroupPresentInfoKHR<'_>>(
            info.p_next,
            vk::StructureType::DEVICE_GROUP_PRESENT_INFO_KHR.as_raw(),
        )
    };
    let device_masks = device_group
        .map(|pointer| {
            let group = unsafe { &*pointer };
            u32_array(group.p_device_masks, group.swapchain_count)
        })
        .unwrap_or_default();
    let device_group_mode = device_group
        .map(|pointer| unsafe { (*pointer).mode.as_raw() })
        .unwrap_or(0);
    let timings = crate::layer::present_timing::present_timings(info);
    let mut swapchains = Vec::with_capacity(swapchain_handles.len());
    let mut images = Vec::new();
    for (index, (swapchain, image_index)) in swapchain_handles.iter().zip(image_indices).enumerate()
    {
        let swapchain_id =
            state::object_id_or_none(ObjectKind::Swapchain, swapchain.as_raw() as usize);
        let image = match state::swapchain_image_of(*swapchain, image_index) {
            Some(image) => image,
            None => {
                state::warning_now(format!(
                    "the presented image {image_index} of swapchain #{} was never enumerated",
                    swapchain_id.raw()
                ));
                godray_core::ObjectId::NONE
            }
        };
        images.push(image);
        swapchains.push(PresentSwapchain {
            swapchain: swapchain_id,
            image,
            image_index,
            device_mask: device_masks.get(index).copied().unwrap_or(1),
            timing: timings.get(index).copied().flatten(),
        });
    }
    let waits = binary_signals(
        info.wait_semaphore_count,
        info.p_wait_semaphores,
        &[],
        &[],
        &[],
    );
    Some(PresentScan {
        swapchains,
        waits,
        device_group_mode,
        frame_boundary: frame_boundary(info.p_next),
    })
}

pub unsafe extern "system" fn present(
    queue: vk::Queue,
    present_info: *const vk::PresentInfoKHR<'_>,
) -> vk::Result {
    let Some(next) = state::queue_next(queue) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(next_present) = next.queue_present else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    if present_info.is_null() {
        return unsafe { next_present(queue, present_info) };
    }
    let info = unsafe { &*present_info };
    if !tables().capturing() {
        {
            let _order = crate::layer::order::submission_order();
            let mut layer = state::layer();
            layer.dispose_faulted();
            layer.scan_watches();
        }
        let result = unsafe { next_present(queue, present_info) };
        if result == vk::Result::ERROR_DEVICE_LOST {
            crate::layer::fault::device_lost("vkQueuePresentKHR", result);
        }
        return result;
    }
    let Some(scan) = scan_present(info) else {
        return unsafe { next_present(queue, present_info) };
    };
    let _stage = crate::layer::order::stage_gate();
    state::note_dirty_queue(queue);
    gate_readbacks(queue);
    let order = crate::layer::order::submission_order();
    let (present, outcome) = {
        let mut layer = state::layer();
        let frame_index = layer.present_count + 1;
        let sequence = layer.reserve_sequence();
        let present = Present {
            sequence,
            queue: layer.queue_id_or_none(queue),
            frame_index,
            present_id: present_id(info),
            device_group_mode: scan.device_group_mode,
            swapchains: scan.swapchains.clone(),
            waits: scan.waits.clone(),
            frame_boundary: scan.frame_boundary.clone(),
        };
        let outcome = layer.begin_present(&present, queue);
        (present, outcome)
    };
    let mut record_only = None;
    let mut snapshot = None;
    let mut boundary = None;
    let mut job = None;
    match outcome {
        crate::layer::frame::PresentOutcome::Boundary(capture) => {
            job = Some(capture);
            boundary = Some(present);
        }
        crate::layer::frame::PresentOutcome::Snapshot(capture) => {
            job = Some(capture);
            snapshot = Some(present);
        }
        crate::layer::frame::PresentOutcome::RecordOnly => record_only = Some(present),
        crate::layer::frame::PresentOutcome::Ignored => {}
    }
    let final_frame = boundary.is_some();
    drop(order);
    let (staged, _) = ordered_stage(job);
    let result = unsafe {
        let _call = crate::layer::gate::driver().enter(queue);
        next_present(queue, present_info)
    };
    let _order = crate::layer::order::submission_order();
    let aggregate_success = matches!(result, vk::Result::SUCCESS | vk::Result::SUBOPTIMAL_KHR);
    let results: Option<Vec<vk::Result>> = if info.p_results.is_null() || !aggregate_success {
        None
    } else {
        Some(unsafe {
            std::slice::from_raw_parts(info.p_results, info.swapchain_count as usize).to_vec()
        })
    };
    let successful = |index: usize| match &results {
        Some(results) => results.get(index).is_some_and(|entry| {
            matches!(*entry, vk::Result::SUCCESS | vk::Result::SUBOPTIMAL_KHR)
        }),
        None => aggregate_success,
    };
    let device_lost = result == vk::Result::ERROR_DEVICE_LOST
        || results
            .as_ref()
            .is_some_and(|results| results.contains(&vk::Result::ERROR_DEVICE_LOST));
    let successes = (0..scan.swapchains.len())
        .filter(|index| successful(*index))
        .count();
    let presented = successes > 0;
    let mut failed_swapchains: Vec<usize> = Vec::new();
    if presented {
        for (index, entry) in scan.swapchains.iter().enumerate() {
            if successful(index) {
                continue;
            }
            failed_swapchains.push(index);
            state::layer().warning(format!(
                "present of swapchain #{} image {} on queue 0x{:x} failed while other swapchains succeeded, so that swapchain is excluded from the frame's present attribution",
                entry.swapchain,
                entry.image,
                queue.as_raw()
            ));
        }
    }
    let refine = |mut present: Present| {
        for index in failed_swapchains.iter().rev() {
            present.swapchains.remove(*index);
        }
        present
    };
    if !presented {
        if record_only.is_some() || snapshot.is_some() || boundary.is_some() {
            discard_staged(staged);
            state::layer().warning(format!(
                "present on queue 0x{:x} returned {result:?}, so the frame was not counted as presented",
                queue.as_raw()
            ));
        }
        if device_lost {
            drop(_order);
            crate::layer::fault::device_lost("vkQueuePresentKHR", vk::Result::ERROR_DEVICE_LOST);
        }
    } else {
        if let Some(present) = record_only {
            state::layer().finish_present(refine(present));
        }
        if let Some(present) = snapshot {
            state::layer().finish_present(refine(present));
        }
        if let Some(present) = boundary {
            state::layer().finish_present(refine(present));
        }
        if staged.is_some() && final_frame {
            drop(_order);
            state::complete_capture();
        }
    }
    result
}
