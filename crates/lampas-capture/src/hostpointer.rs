use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use lampas_core::ObjectId;

const DIFF_GAP_TOLERANCE: usize = 64;

struct Region {
    pointer: usize,
    size: usize,
    shadow: Vec<u8>,
    pending: Vec<(Option<usize>, u64, u64)>,
}

fn regions() -> &'static Mutex<BTreeMap<ObjectId, Region>> {
    static REGIONS: OnceLock<Mutex<BTreeMap<ObjectId, Region>>> = OnceLock::new();
    REGIONS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn lock() -> MutexGuard<'static, BTreeMap<ObjectId, Region>> {
    regions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn fence_queues() -> &'static Mutex<BTreeMap<ObjectId, usize>> {
    static FENCES: OnceLock<Mutex<BTreeMap<ObjectId, usize>>> = OnceLock::new();
    FENCES.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn bytes(pointer: usize, size: usize) -> &'static [u8] {
    unsafe { std::slice::from_raw_parts(pointer as *const u8, size) }
}

pub fn register(memory: ObjectId, pointer: usize, size: u64) {
    if memory.is_none() || pointer == 0 || size == 0 {
        return;
    }
    let Ok(size) = usize::try_from(size) else {
        return;
    };
    let shadow = bytes(pointer, size).to_vec();
    lock().insert(
        memory,
        Region {
            pointer,
            size,
            shadow,
            pending: Vec::new(),
        },
    );
}

pub fn unregister(memory: ObjectId) {
    lock().remove(&memory);
}

pub fn contains(memory: ObjectId) -> bool {
    lock().contains_key(&memory)
}

pub fn clear() {
    lock().clear();
    fence_queues()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
}

pub fn aliases(memory: ObjectId) -> Vec<(ObjectId, u64)> {
    let guard = lock();
    let Some(pointer) = guard.get(&memory).map(|region| region.pointer) else {
        return Vec::new();
    };
    guard
        .iter()
        .filter(|(id, region)| **id != memory && region.pointer == pointer)
        .map(|(id, region)| (*id, region.size as u64))
        .collect()
}

pub fn note_device_write(queue: Option<usize>, memory: ObjectId, start: u64, end: u64) {
    if memory.is_none() || end <= start {
        return;
    }
    let mut guard = lock();
    let Some(pointer) = guard.get(&memory).map(|region| region.pointer) else {
        return;
    };
    for region in guard
        .values_mut()
        .filter(|region| region.pointer == pointer)
    {
        let size = region.size as u64;
        let first = start.min(size);
        let last = end.min(size);
        if last > first {
            let pending = (queue, first, last);
            if !region.pending.contains(&pending) {
                region.pending.push(pending);
            }
        }
    }
}

pub fn note_fence_queue(fence: ObjectId, queue: usize) {
    if fence.is_none() {
        return;
    }
    fence_queues()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(fence, queue);
}

pub fn complete_fence(fence: ObjectId) {
    complete_fences(&[fence]);
}

pub fn complete_fences(fences: &[ObjectId]) {
    let queues: Vec<usize> = {
        let mut table = fence_queues()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        fences
            .iter()
            .filter_map(|fence| table.remove(fence))
            .collect()
    };
    if queues.is_empty() {
        return;
    }
    let mut guard = lock();
    for region in guard.values_mut() {
        region
            .pending
            .retain(|(queue, _, _)| !queue.is_some_and(|value| queues.contains(&value)));
    }
}

pub fn clear_queue_pending(queue: usize) {
    let mut guard = lock();
    for region in guard.values_mut() {
        region
            .pending
            .retain(|(pending, _, _)| *pending != Some(queue));
    }
}

pub fn clear_pending() {
    let mut guard = lock();
    for region in guard.values_mut() {
        region.pending.clear();
    }
}

fn merge_covered(start: u64, end: u64, pending: &[(Option<usize>, u64, u64)]) -> Vec<(u64, u64)> {
    let mut covered: Vec<(u64, u64)> = pending
        .iter()
        .filter_map(|(_, first, last)| {
            let first = (*first).max(start);
            let last = (*last).min(end);
            (last > first).then_some((first, last))
        })
        .collect();
    covered.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(covered.len());
    for (first, last) in covered {
        match merged.last_mut() {
            Some(entry) if first <= entry.1 => entry.1 = entry.1.max(last),
            _ => merged.push((first, last)),
        }
    }
    merged
}

fn emit_uncovered(
    memory: ObjectId,
    start: u64,
    bytes: &[u8],
    covered: &[(u64, u64)],
    writes: &mut Vec<(ObjectId, u64, Vec<u8>)>,
) {
    let end = start + bytes.len() as u64;
    let mut cursor = start;
    for &(first, last) in covered {
        if first > cursor {
            let lower = (cursor - start) as usize;
            let upper = (first - start) as usize;
            writes.push((memory, cursor, bytes[lower..upper].to_vec()));
        }
        cursor = cursor.max(last);
    }
    if cursor < end {
        let lower = (cursor - start) as usize;
        writes.push((memory, cursor, bytes[lower..].to_vec()));
    }
}

fn consume_pending(pending: &mut Vec<(Option<usize>, u64, u64)>, spans: &[(u64, Vec<u8>)]) {
    let mut remaining = Vec::with_capacity(pending.len());
    for &(queue, first, last) in pending.iter() {
        let mut segments = vec![(first, last)];
        for (start, bytes) in spans {
            let span_start = *start;
            let span_end = span_start + bytes.len() as u64;
            let mut next = Vec::with_capacity(segments.len());
            for (segment_start, segment_end) in segments {
                if segment_end <= span_start || segment_start >= span_end {
                    next.push((segment_start, segment_end));
                    continue;
                }
                if segment_start < span_start {
                    next.push((segment_start, span_start));
                }
                if segment_end > span_end {
                    next.push((span_end, segment_end));
                }
            }
            segments = next;
        }
        for (segment_start, segment_end) in segments {
            if segment_end > segment_start {
                remaining.push((queue, segment_start, segment_end));
            }
        }
    }
    *pending = remaining;
}

fn diff(region: &mut Region, current: &[u8], spans: &mut Vec<(u64, Vec<u8>)>) {
    let length = region.size.min(current.len());
    let mut index = 0usize;
    while index < length {
        let mut mismatch = None;
        while index + 8 <= length {
            let left = u64::from_ne_bytes(current[index..index + 8].try_into().expect("eight"));
            let right =
                u64::from_ne_bytes(region.shadow[index..index + 8].try_into().expect("eight"));
            let xor = left ^ right;
            if xor != 0 {
                mismatch = Some(index + (xor.trailing_zeros() / 8) as usize);
                break;
            }
            index += 8;
        }
        if mismatch.is_none() {
            while index < length {
                if current[index] != region.shadow[index] {
                    mismatch = Some(index);
                    break;
                }
                index += 1;
            }
        }
        let Some(first) = mismatch else {
            break;
        };
        let mut last = first;
        index = first + 1;
        while index < length {
            if current[index] != region.shadow[index] {
                last = index;
            } else if index - last > DIFF_GAP_TOLERANCE {
                break;
            }
            index += 1;
        }
        let end = last + 1;
        region.shadow[first..end].copy_from_slice(&current[first..end]);
        spans.push((first as u64, current[first..end].to_vec()));
    }
}

pub fn scan() -> crate::watch::Sweep {
    let mut guard = lock();
    if guard.is_empty() {
        return crate::watch::Sweep::empty();
    }
    let mut writes = Vec::new();
    for (memory, region) in guard.iter_mut() {
        let current = bytes(region.pointer, region.size);
        let mut spans = Vec::new();
        diff(region, current, &mut spans);
        if spans.is_empty() {
            continue;
        }
        for (start, bytes) in &spans {
            let covered = merge_covered(*start, *start + bytes.len() as u64, &region.pending);
            emit_uncovered(*memory, *start, bytes, &covered, &mut writes);
        }
        consume_pending(&mut region.pending, &spans);
    }
    crate::watch::Sweep::from_writes(writes)
}

#[cfg(test)]
mod tests {
    use super::*;

    static SERIAL: Mutex<()> = Mutex::new(());

    fn serial() -> MutexGuard<'static, ()> {
        SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[test]
    fn scan_reports_changed_runs_and_updates_the_shadow() {
        let _guard = serial();
        let memory = ObjectId::from_raw(0x9001);
        let mut storage = vec![0u8; 4096];
        register(memory, storage.as_mut_ptr() as usize, storage.len() as u64);
        assert!(scan().writes().is_empty());
        storage[10..14].copy_from_slice(&[1, 2, 3, 4]);
        storage[4000] = 9;
        let sweep = scan();
        assert_eq!(sweep.writes().len(), 2);
        assert_eq!(sweep.writes()[0].0, memory);
        assert_eq!(sweep.writes()[0].1, 10);
        assert_eq!(sweep.writes()[0].2, [1, 2, 3, 4]);
        assert_eq!(sweep.writes()[1].1, 4000);
        assert_eq!(sweep.writes()[1].2, [9]);
        assert!(scan().writes().is_empty());
        unregister(memory);
        assert!(!contains(memory));
    }

    #[test]
    fn scan_merges_nearby_changes_into_one_write() {
        let _guard = serial();
        let memory = ObjectId::from_raw(0x9002);
        let mut storage = vec![0u8; 256];
        register(memory, storage.as_mut_ptr() as usize, storage.len() as u64);
        storage[10] = 1;
        storage[30] = 2;
        let sweep = scan();
        assert_eq!(sweep.writes().len(), 1);
        assert_eq!(sweep.writes()[0].1, 10);
        assert_eq!(sweep.writes()[0].2.len(), 21);
        assert_eq!(sweep.writes()[0].2[0], 1);
        assert_eq!(sweep.writes()[0].2[20], 2);
        unregister(memory);
    }

    #[test]
    fn device_writes_mask_matching_changes_across_shared_pointer_aliases() {
        let _guard = serial();
        let first = ObjectId::from_raw(0x9003);
        let second = ObjectId::from_raw(0x9004);
        let mut storage = vec![0u8; 256];
        let pointer = storage.as_mut_ptr() as usize;
        register(first, pointer, storage.len() as u64);
        register(second, pointer, storage.len() as u64);
        note_device_write(Some(7), first, 0, 256);
        storage[0..64].fill(0xaa);
        let sweep = scan();
        assert!(sweep.writes().is_empty());
        storage[0] = 0x55;
        let sweep = scan();
        assert_eq!(sweep.writes().len(), 2);
        assert!(sweep.writes().iter().any(|(memory, start, bytes)| {
            *memory == first && *start == 0 && bytes.as_slice() == [0x55]
        }));
        assert!(sweep.writes().iter().any(|(memory, start, bytes)| {
            *memory == second && *start == 0 && bytes.as_slice() == [0x55]
        }));
        unregister(first);
        unregister(second);
        assert!(!contains(first));
        assert!(!contains(second));
    }

    #[test]
    fn queue_completion_clears_unconsumed_device_ranges() {
        let _guard = serial();
        let memory = ObjectId::from_raw(0x9005);
        let mut storage = vec![0u8; 256];
        register(memory, storage.as_mut_ptr() as usize, storage.len() as u64);
        note_device_write(Some(9), memory, 0, 64);
        assert!(scan().writes().is_empty());
        clear_queue_pending(9);
        storage[4] = 7;
        let sweep = scan();
        assert_eq!(sweep.writes().len(), 1);
        assert_eq!(sweep.writes()[0].1, 4);
        assert_eq!(sweep.writes()[0].2, [7]);
        unregister(memory);
    }

    #[test]
    fn fence_completion_clears_the_submitting_queue() {
        let _guard = serial();
        let memory = ObjectId::from_raw(0x9006);
        let fence = ObjectId::from_raw(0x9007);
        let mut storage = vec![0u8; 256];
        register(memory, storage.as_mut_ptr() as usize, storage.len() as u64);
        note_fence_queue(fence, 11);
        note_device_write(Some(11), memory, 0, 32);
        note_device_write(Some(12), memory, 64, 96);
        complete_fence(fence);
        storage[0] = 1;
        storage[64] = 2;
        let sweep = scan();
        assert_eq!(sweep.writes().len(), 1);
        assert_eq!(sweep.writes()[0].1, 0);
        assert_eq!(sweep.writes()[0].2.len(), 64);
        assert_eq!(sweep.writes()[0].2[0], 1);
        unregister(memory);
    }

    #[test]
    fn clear_drops_all_regions() {
        let _guard = serial();
        let memory = ObjectId::from_raw(0x9008);
        let mut storage = vec![0u8; 64];
        register(memory, storage.as_mut_ptr() as usize, storage.len() as u64);
        assert!(contains(memory));
        clear();
        assert!(!contains(memory));
    }
}
