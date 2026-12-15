use std::collections::BTreeMap;

use ash::vk::{self, Handle};
use lampas_core::ObjectId;

use crate::readback::CaptureJob;
use crate::state::{self, DgcTokenRange, ResourceEntry, tables};

const BIND_COMMAND_BYTES: u64 = 16;

struct StreamRead {
    buffer: vk::Buffer,
    offset: u64,
    size: u64,
    range: DgcTokenRange,
    source: ObjectId,
}

fn token_reads(job: &CaptureJob, warnings: &mut Vec<String>) -> BTreeMap<usize, Vec<StreamRead>> {
    let resources = tables().resources_read();
    let mut grouped: BTreeMap<usize, Vec<StreamRead>> = BTreeMap::new();
    for &range in &job.dgc_tokens {
        let (device, total, readable) = match resources.get(&range.stream) {
            Some(ResourceEntry::Buffer {
                device,
                size,
                readable,
                ..
            }) => (*device, *size, *readable),
            _ => {
                warnings.push(format!(
                    "NV generated commands token stream buffer #{} cannot be read because the capture no longer holds it",
                    range.stream
                ));
                continue;
            }
        };
        if !readable {
            warnings.push(format!(
                "NV generated commands token stream buffer #{} cannot be read because it has no transfer support",
                range.stream
            ));
            continue;
        }
        let Some(handle) = tables().handles().handle(range.stream) else {
            warnings.push(format!(
                "NV generated commands token stream buffer #{} cannot be read because its handle was not captured",
                range.stream
            ));
            continue;
        };
        let Some(lampas_model::vulkan::Object::Buffer(object)) =
            state::object_clone_of(range.stream)
        else {
            warnings.push(format!(
                "NV generated commands token stream buffer #{} cannot be read because the capture no longer holds its binding",
                range.stream
            ));
            continue;
        };
        if object.memory.memory.is_none() {
            warnings.push(format!(
                "NV generated commands token stream buffer #{} cannot be read because it is not bound to memory",
                range.stream
            ));
            continue;
        }
        let Some(span) = u64::from(range.sequences)
            .checked_sub(1)
            .and_then(|last| last.checked_mul(range.stride))
            .and_then(|shift| shift.checked_add(u64::from(range.token_offset)))
            .and_then(|start| start.checked_add(BIND_COMMAND_BYTES))
        else {
            state::blocker_now(format!(
                "NV generated commands token range in stream buffer #{} overflows its own byte space",
                range.stream
            ));
            continue;
        };
        if range.base.checked_add(span).is_none_or(|end| end > total) {
            state::blocker_now(format!(
                "NV generated commands token range in stream buffer #{} reaches beyond its {total} bytes, so the bound vertex or index buffer cannot be discovered",
                range.stream
            ));
            continue;
        }
        if span == 0 {
            continue;
        }
        grouped.entry(device).or_default().push(StreamRead {
            buffer: vk::Buffer::from_raw(handle as u64),
            offset: range.base,
            size: span,
            range,
            source: range.stream,
        });
    }
    grouped
}

fn target_scheduled(job: &CaptureJob, target: ObjectId) -> bool {
    job.snapshots
        .iter()
        .any(|snapshot| snapshot.buffers.iter().any(|request| request.id == target))
}

fn discover_device(
    job: &mut CaptureJob,
    snapshot: usize,
    reads: Vec<StreamRead>,
    warnings: &mut Vec<String>,
) {
    for read in reads {
        let ranges = [(read.buffer, read.offset, read.size)];
        let Some(contents) = job.snapshots[snapshot].read_ranges(&ranges, warnings) else {
            warnings.push(format!(
                "NV generated commands token stream buffer #{} could not be read back",
                read.source
            ));
            continue;
        };
        let Some(bytes) = contents.into_iter().next() else {
            continue;
        };
        let mut targets = Vec::new();
        for sequence in 0..u64::from(read.range.sequences) {
            let Some(offset) = sequence
                .checked_mul(read.range.stride)
                .and_then(|shift| shift.checked_add(u64::from(read.range.token_offset)))
            else {
                state::blocker_now(format!(
                    "NV generated commands token offset in stream buffer #{} overflows",
                    read.source
                ));
                break;
            };
            let Ok(offset) = usize::try_from(offset) else {
                state::blocker_now(format!(
                    "NV generated commands token offset in stream buffer #{} exceeds this address space",
                    read.source
                ));
                break;
            };
            let Some(chunk) = bytes.get(offset..offset + BIND_COMMAND_BYTES as usize) else {
                state::blocker_now(format!(
                    "NV generated commands token in stream buffer #{} does not cover sequence {sequence}",
                    read.source
                ));
                break;
            };
            let address = u64::from_le_bytes(chunk[0..8].try_into().expect("eight bytes"));
            let size = u64::from(u32::from_le_bytes(
                chunk[8..12].try_into().expect("four bytes"),
            ));
            if address == 0 || size == 0 {
                continue;
            }
            let Some((target, _)) = state::buffer_span_at_address(address, size) else {
                state::blocker_now(format!(
                    "NV generated commands sequence {sequence} in stream buffer #{} names device address {address:#x} of {size} byte(s), which does not belong to a captured buffer, so the bound vertex or index buffer cannot be captured",
                    read.source
                ));
                continue;
            };
            if !target_scheduled(job, target) {
                targets.push((target, address));
            }
        }
        for (target, address) in targets {
            if target_scheduled(job, target) {
                continue;
            }
            let Some(request) = crate::frame::buffer_request(target) else {
                state::blocker_now(format!(
                    "NV generated commands names vertex or index buffer #{target} at device address {address:#x}, which cannot be captured as content, so replay cannot draw with it",
                ));
                continue;
            };
            state::note_discovered_target(target);
            job.snapshots[snapshot].buffers.push(request);
        }
    }
}

pub fn discover(job: &mut CaptureJob) -> Vec<String> {
    if job.dgc_tokens.is_empty() {
        return Vec::new();
    }
    let mut warnings = Vec::new();
    let grouped = token_reads(job, &mut warnings);
    for (device, reads) in grouped {
        let Some(snapshot) = job
            .snapshots
            .iter()
            .position(|snapshot| snapshot.device_index == device)
        else {
            warnings.push(format!(
                "NV generated commands token stream buffers on vk device 0x{device:x} cannot be read because the capture scheduled no snapshot for that device"
            ));
            continue;
        };
        discover_device(job, snapshot, reads, &mut warnings);
    }
    warnings
}
