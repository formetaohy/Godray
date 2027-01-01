use std::collections::{BTreeMap, BTreeSet};

use ash::vk::{self, Handle};
use godray_core::ObjectId;

use crate::layer::readback::CaptureJob;
use crate::layer::state::{self, DGC_TOKEN_COUNT, DgcTokenRange, ResourceEntry, tables};

const TOKEN_BYTES: u64 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ReadKey {
    device: usize,
    source: ObjectId,
    offset: u64,
    size: u64,
}

struct Work {
    probe: DgcTokenRange,
    device: usize,
    total: u64,
    count: Option<u32>,
    sequences: Vec<u64>,
}

fn source_buffer(source: ObjectId, device: usize) -> Result<(vk::Buffer, u64), String> {
    let resources = tables().resources_read();
    let (total, readable) = match resources.get(&source) {
        Some(ResourceEntry::Buffer {
            device: owner,
            size,
            readable,
            ..
        }) if *owner == device => (*size, *readable),
        _ => {
            return Err(format!(
                "generated commands buffer #{source} cannot be read because the capture no longer holds it"
            ));
        }
    };
    if !readable {
        return Err(format!(
            "generated commands buffer #{source} cannot be read because it has no transfer support"
        ));
    }
    let Some(handle) = tables().handles().handle(source) else {
        return Err(format!(
            "generated commands buffer #{source} cannot be read because its handle was not captured"
        ));
    };
    let Some(godray_model::vulkan::Object::Buffer(object)) = state::object_clone_of(source) else {
        return Err(format!(
            "generated commands buffer #{source} cannot be read because the capture no longer holds its binding"
        ));
    };
    if object.memory.memory.is_none() {
        return Err(format!(
            "generated commands buffer #{source} cannot be read because it is not bound to memory"
        ));
    }
    Ok((vk::Buffer::from_raw(handle as u64), total))
}

fn read_requests(
    job: &CaptureJob,
    keys: &BTreeSet<ReadKey>,
    warnings: &mut Vec<String>,
) -> BTreeMap<ReadKey, Vec<u8>> {
    let mut grouped: BTreeMap<usize, Vec<(ReadKey, vk::Buffer)>> = BTreeMap::new();
    for &key in keys {
        if key.size == 0 {
            continue;
        }
        let (buffer, total) = match source_buffer(key.source, key.device) {
            Ok(value) => value,
            Err(message) => {
                warnings.push(message);
                continue;
            }
        };
        if key
            .offset
            .checked_add(key.size)
            .is_none_or(|end| end > total)
        {
            state::blocker_now(format!(
                "generated commands read {size} byte(s) at offset {offset} of buffer #{}, beyond its {total} byte(s)",
                key.source,
                size = key.size,
                offset = key.offset
            ));
            continue;
        }
        grouped.entry(key.device).or_default().push((key, buffer));
    }
    let mut output = BTreeMap::new();
    for (device, entries) in grouped {
        let Some(snapshot) = job
            .snapshots
            .iter()
            .find(|snapshot| snapshot.device_index == device)
        else {
            warnings.push(format!(
                "generated commands buffers on vk device 0x{device:x} cannot be read because the capture scheduled no snapshot for that device"
            ));
            continue;
        };
        let ranges: Vec<(vk::Buffer, u64, u64)> = entries
            .iter()
            .map(|(key, buffer)| (*buffer, key.offset, key.size))
            .collect();
        let Some(contents) = snapshot.read_ranges(&ranges, warnings) else {
            warnings.push("generated commands buffer contents could not be read back".to_owned());
            continue;
        };
        for ((key, _), bytes) in entries.into_iter().zip(contents) {
            output.insert(key, bytes);
        }
    }
    output
}

fn target_scheduled(job: &CaptureJob, target: ObjectId) -> bool {
    job.snapshots
        .iter()
        .any(|snapshot| snapshot.buffers.iter().any(|request| request.id == target))
}

pub fn discover(job: &mut CaptureJob) -> Vec<String> {
    if job.dgc_tokens.is_empty() {
        return Vec::new();
    }
    let probes = job.dgc_tokens.clone();
    let mut warnings = Vec::new();
    let mut work = Vec::new();
    for probe in probes {
        if probe.sequences == 0 || probe.stream.is_none() {
            continue;
        }
        let resources = tables().resources_read();
        let (device, total) = match resources.get(&probe.stream) {
            Some(ResourceEntry::Buffer { device, size, .. }) => (*device, *size),
            _ => {
                warnings.push(format!(
                    "generated commands token stream buffer #{} cannot be read because the capture no longer holds it",
                    probe.stream
                ));
                continue;
            }
        };
        match source_buffer(probe.stream, device) {
            Ok(_) => work.push(Work {
                probe,
                device,
                total,
                count: None,
                sequences: Vec::new(),
            }),
            Err(message) => warnings.push(message),
        }
    }
    let count_keys: BTreeSet<ReadKey> = work
        .iter()
        .filter(|work| !work.probe.count_buffer.is_none())
        .map(|work| ReadKey {
            device: work.device,
            source: work.probe.count_buffer,
            offset: work.probe.count_offset,
            size: 4,
        })
        .collect();
    let count_reads = read_requests(job, &count_keys, &mut warnings);
    let mut active = Vec::new();
    for mut item in work {
        item.count = if item.probe.count_buffer.is_none() {
            Some(item.probe.sequences)
        } else {
            let key = ReadKey {
                device: item.device,
                source: item.probe.count_buffer,
                offset: item.probe.count_offset,
                size: 4,
            };
            count_reads.get(&key).map(|bytes| {
                let value = u32::from_le_bytes(bytes[..4].try_into().expect("four bytes"));
                value.min(item.probe.sequences)
            })
        };
        active.push(item);
    }
    let index_keys: BTreeSet<ReadKey> = active
        .iter()
        .filter_map(|work| {
            let count = work.count?;
            if count == 0 || work.probe.index_buffer.is_none() {
                return None;
            }
            Some(ReadKey {
                device: work.device,
                source: work.probe.index_buffer,
                offset: work.probe.index_offset,
                size: u64::from(count) * 4,
            })
        })
        .collect();
    let index_reads = read_requests(job, &index_keys, &mut warnings);
    let mut valid = Vec::new();
    for mut item in active {
        let Some(count) = item.count else {
            continue;
        };
        if item.probe.index_buffer.is_none() {
            item.sequences = (0..u64::from(count)).collect();
        } else if count != 0 {
            let key = ReadKey {
                device: item.device,
                source: item.probe.index_buffer,
                offset: item.probe.index_offset,
                size: u64::from(count) * 4,
            };
            let Some(bytes) = index_reads.get(&key) else {
                continue;
            };
            item.sequences = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|chunk| u64::from(u32::from_le_bytes(*chunk)))
                .collect();
        }
        if item.sequences.is_empty() {
            continue;
        }
        valid.push(item);
    }
    let mut token_keys = BTreeSet::new();
    for item in &valid {
        for &sequence in &item.sequences {
            let offset = sequence
                .checked_mul(item.probe.stride)
                .and_then(|shift| u64::from(item.probe.token_offset).checked_add(shift))
                .and_then(|relative| item.probe.base.checked_add(relative));
            let Some(offset) = offset else {
                state::blocker_now(format!(
                    "generated commands token offset in stream buffer #{} overflows",
                    item.probe.stream
                ));
                continue;
            };
            if offset
                .checked_add(TOKEN_BYTES)
                .is_none_or(|end| end > item.total)
            {
                state::blocker_now(format!(
                    "generated commands token in stream buffer #{} reaches offset {offset}, beyond its {} byte(s)",
                    item.probe.stream, item.total
                ));
                continue;
            }
            token_keys.insert(ReadKey {
                device: item.device,
                source: item.probe.stream,
                offset,
                size: TOKEN_BYTES,
            });
        }
    }
    let token_reads = read_requests(job, &token_keys, &mut warnings);
    for item in &valid {
        let snapshot = job
            .snapshots
            .iter()
            .position(|snapshot| snapshot.device_index == item.device);
        let Some(snapshot) = snapshot else {
            warnings.push(format!(
                "generated commands discover targets on vk device 0x{:x} without a scheduled snapshot",
                item.device
            ));
            continue;
        };
        for &sequence in &item.sequences {
            let Some(offset) = sequence
                .checked_mul(item.probe.stride)
                .and_then(|shift| u64::from(item.probe.token_offset).checked_add(shift))
                .and_then(|relative| item.probe.base.checked_add(relative))
            else {
                continue;
            };
            let key = ReadKey {
                device: item.device,
                source: item.probe.stream,
                offset,
                size: TOKEN_BYTES,
            };
            let Some(chunk) = token_reads.get(&key) else {
                continue;
            };
            let address = u64::from_le_bytes(chunk[0..8].try_into().expect("eight bytes"));
            if address == 0 {
                continue;
            }
            let target = if item.probe.kind == DGC_TOKEN_COUNT {
                state::buffer_at_address(address).map(|(target, _)| target)
            } else {
                let size = u64::from(u32::from_le_bytes(
                    chunk[8..12].try_into().expect("four bytes"),
                ));
                if size == 0 {
                    state::buffer_at_address(address).map(|(target, _)| target)
                } else {
                    state::buffer_span_at_address(address, size).map(|(target, _)| target)
                }
            };
            let Some(target) = target else {
                state::blocker_now(format!(
                    "generated commands sequence {sequence} in stream buffer #{} names device address {address:#x}, which does not belong to a captured buffer, so the referenced buffer cannot be captured",
                    item.probe.stream
                ));
                continue;
            };
            if target_scheduled(job, target) {
                continue;
            }
            let Some(request) = crate::layer::frame::buffer_request(target) else {
                state::blocker_now(format!(
                    "generated commands reference buffer #{target} at device address {address:#x}, which cannot be captured as content, so replay cannot draw with it"
                ));
                continue;
            };
            state::note_discovered_target(target);
            job.snapshots[snapshot].buffers.push(request);
        }
    }
    warnings
}
