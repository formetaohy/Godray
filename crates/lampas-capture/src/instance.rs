use std::collections::BTreeMap;

use ash::vk::{self, Handle};
use lampas_core::ObjectId;

use crate::readback::CaptureJob;
use crate::state::{self, ResourceEntry, tables};

const INSTANCE_BYTES: u64 = 64;

struct PointerRead {
    buffer: vk::Buffer,
    offset: u64,
    size: u64,
    source: ObjectId,
}

fn reads_by_device(
    job: &CaptureJob,
    warnings: &mut Vec<String>,
) -> BTreeMap<usize, Vec<PointerRead>> {
    let resources = tables().resources_read();
    let mut grouped: BTreeMap<usize, Vec<PointerRead>> = BTreeMap::new();
    for &(buffer, offset, size) in &job.instance_pointers {
        let (device, total, readable) = match resources.get(&buffer) {
            Some(ResourceEntry::Buffer {
                device,
                size,
                readable,
                ..
            }) => (*device, *size, *readable),
            _ => {
                warnings.push(format!(
                    "acceleration structure instance pointers in buffer #{buffer} cannot be read because the capture no longer holds the buffer"
                ));
                continue;
            }
        };
        if !readable {
            warnings.push(format!(
                "acceleration structure instance pointers in buffer #{buffer} cannot be read because the buffer has no transfer support"
            ));
            continue;
        }
        let Some(handle) = tables().handles().handle(buffer) else {
            warnings.push(format!(
                "acceleration structure instance pointers in buffer #{buffer} cannot be read because its handle was not captured"
            ));
            continue;
        };
        let start = offset.min(total);
        let bytes = if size == 0 {
            total.saturating_sub(start)
        } else {
            size.min(total.saturating_sub(start))
        };
        if bytes == 0 {
            continue;
        }
        let Some(lampas_model::vulkan::Object::Buffer(object)) = state::object_clone_of(buffer)
        else {
            warnings.push(format!(
                "acceleration structure instance pointers in buffer #{buffer} cannot be read because the capture no longer holds its binding"
            ));
            continue;
        };
        let Some(memory) = object.memory.memory else {
            warnings.push(format!(
                "acceleration structure instance pointers in buffer #{buffer} cannot be read because the buffer is not bound to memory"
            ));
            continue;
        };
        let memory_start = object.memory.offset.saturating_add(start);
        let memory_end = memory_start.saturating_add(bytes);
        if crate::writerproof::write_overlaps(memory, memory_start, memory_end)
            .iter()
            .any(|(_, _, writer)| *writer != crate::writerproof::OverlapWriter::Host)
        {
            state::blocker_now(format!(
                "acceleration structure instance pointers in buffer #{buffer} are written by device commands inside the captured frame, so the build-time pointer values cannot be proven"
            ));
            continue;
        }
        grouped.entry(device).or_default().push(PointerRead {
            buffer: vk::Buffer::from_raw(handle as u64),
            offset: start,
            size: bytes,
            source: buffer,
        });
    }
    grouped
}

fn target_scheduled(job: &CaptureJob, target: ObjectId) -> bool {
    job.snapshots
        .iter()
        .any(|snapshot| snapshot.buffers.iter().any(|request| request.id == target))
}

fn add_target(
    job: &mut CaptureJob,
    snapshot: usize,
    target: ObjectId,
    pointer: u64,
    warnings: &mut Vec<String>,
) {
    if target_scheduled(job, target) {
        return;
    }
    let Some(request) = crate::frame::buffer_request(target) else {
        warnings.push(format!(
            "acceleration structure instance pointer {pointer:#x} belongs to buffer #{target}, which cannot be captured as content"
        ));
        return;
    };
    state::note_instance_target(target);
    job.snapshots[snapshot].buffers.push(request);
}

pub fn discover(job: &mut CaptureJob) -> Vec<String> {
    if job.instance_pointers.is_empty() {
        return Vec::new();
    }
    let mut warnings = Vec::new();
    let grouped = reads_by_device(job, &mut warnings);
    for (device, reads) in grouped {
        let Some(snapshot) = job
            .snapshots
            .iter()
            .position(|snapshot| snapshot.device_index == device)
        else {
            warnings.push(format!(
                "acceleration structure instance pointers on vk device 0x{device:x} cannot be read because the capture scheduled no snapshot for that device"
            ));
            continue;
        };
        let ranges: Vec<(vk::Buffer, u64, u64)> = reads
            .iter()
            .map(|read| (read.buffer, read.offset, read.size))
            .collect();
        let Some(contents) = job.snapshots[snapshot].read_ranges(&ranges, &mut warnings) else {
            warnings.push(format!(
                "acceleration structure instance pointers on vk device 0x{device:x} could not be read back"
            ));
            continue;
        };
        for (read, bytes) in reads.iter().zip(contents) {
            for (index, chunk) in bytes.as_chunks::<8>().0.iter().enumerate() {
                let pointer = u64::from_le_bytes(*chunk);
                if pointer == 0 {
                    continue;
                }
                let Some((target, _)) = state::buffer_span_at_address(pointer, INSTANCE_BYTES)
                else {
                    state::blocker_now(format!(
                        "acceleration structure instance pointer {pointer:#x} at index {index} of buffer #{} does not belong to a captured buffer, so replay cannot rebuild the instance array",
                        read.source
                    ));
                    continue;
                };
                add_target(job, snapshot, target, pointer, &mut warnings);
            }
        }
    }
    warnings
}
