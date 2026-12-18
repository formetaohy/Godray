use lampas_core::ObjectId;
use lampas_model::vulkan::{HostWrite, Object};

use crate::state::{self, Layer, tables};

#[derive(Clone, Copy)]
struct ResourceSpan {
    memory: ObjectId,
    bind: u64,
    size: u64,
}

fn resource_span(resource: ObjectId) -> Option<ResourceSpan> {
    let object = state::object_clone_of(resource)?;
    let (memory, sparse, fallback) = match object {
        Object::Buffer(buffer) => (buffer.memory, buffer.sparse(), buffer.size),
        Object::Image(image) => (image.memory, image.sparse(), 0),
        _ => return None,
    };
    if sparse {
        return None;
    }
    let bind = memory.memory?;
    Some(ResourceSpan {
        memory: bind,
        bind: memory.offset,
        size: memory.size.max(fallback),
    })
}

struct Attributed {
    resource: ObjectId,
    offset: u64,
    memory: ObjectId,
    memory_offset: u64,
    data: Vec<u8>,
}

fn resolve_owner_spans(
    memory: ObjectId,
    cache: &mut std::collections::BTreeMap<ObjectId, Vec<(ObjectId, ResourceSpan)>>,
) -> Vec<(ObjectId, ResourceSpan)> {
    cache
        .entry(memory)
        .or_insert_with(|| {
            let owners: Vec<state::MemoryOwner> = tables()
                .memory_owners_read()
                .get(&memory)
                .cloned()
                .unwrap_or_default();
            owners
                .into_iter()
                .filter_map(|owner| {
                    resource_span(owner.resource)
                        .filter(|span| span.memory == memory)
                        .map(|span| (owner.resource, span))
                })
                .collect()
        })
        .clone()
}

fn attribute_segment(
    memory: ObjectId,
    start: u64,
    bytes: &[u8],
    cache: &mut std::collections::BTreeMap<ObjectId, Vec<(ObjectId, ResourceSpan)>>,
    into: &mut Vec<Attributed>,
) {
    let end = start.saturating_add(bytes.len() as u64);
    let owners = resolve_owner_spans(memory, cache);
    let mut covered: Vec<(u64, u64)> = Vec::new();
    for (resource, span) in owners {
        let first = start.max(span.bind);
        let last = end.min(span.bind.saturating_add(span.size));
        if last <= first {
            continue;
        }
        covered.push((first, last));
        let lower = usize::try_from(first - start).unwrap_or(0);
        let upper = usize::try_from(last - start).unwrap_or(0);
        if upper <= lower || upper > bytes.len() {
            continue;
        }
        into.push(Attributed {
            resource,
            offset: first - span.bind,
            memory,
            memory_offset: first,
            data: bytes[lower..upper].to_vec(),
        });
    }
    covered.sort_unstable();
    let mut cursor = start;
    for (first, last) in covered {
        if first > cursor {
            push_uncovered(memory, cursor, first, start, bytes, into);
        }
        cursor = cursor.max(last);
    }
    if end > cursor {
        push_uncovered(memory, cursor, end, start, bytes, into);
    }
}

fn push_uncovered(
    memory: ObjectId,
    first: u64,
    last: u64,
    start: u64,
    bytes: &[u8],
    into: &mut Vec<Attributed>,
) {
    let lower = usize::try_from(first - start).unwrap_or(0);
    let upper = usize::try_from(last - start).unwrap_or(0);
    if upper <= lower || upper > bytes.len() {
        return;
    }
    into.push(Attributed {
        resource: memory,
        offset: first,
        memory,
        memory_offset: first,
        data: bytes[lower..upper].to_vec(),
    });
}

fn overlap_message(
    prefix: &str,
    overlapping: &[(ObjectId, u64, u64, crate::writerproof::OverlapWriter)],
) -> String {
    let mut unique: std::collections::BTreeMap<
        (ObjectId, u64, u64),
        crate::writerproof::OverlapWriter,
    > = std::collections::BTreeMap::new();
    for (memory, first, last, writer) in overlapping {
        let entry = unique.entry((*memory, *first, *last)).or_insert(*writer);
        if *writer != crate::writerproof::OverlapWriter::Host {
            *entry = *writer;
        }
    }
    let mut message = String::from(prefix);
    for (index, ((memory, first, last), writer)) in unique.iter().take(8).enumerate() {
        message.push_str(if index == 0 { ": " } else { ", " });
        let writer = match writer {
            crate::writerproof::OverlapWriter::Host => "host",
            crate::writerproof::OverlapWriter::Device => "device",
            crate::writerproof::OverlapWriter::Unordered => "unordered",
        };
        message.push_str(&format!(
            "#{}@{}..{} (final writer {writer})",
            memory.raw(),
            first,
            last
        ));
    }
    if unique.len() > 8 {
        message.push_str(&format!(" (+{} more)", unique.len() - 8));
    }
    message
}

fn final_overlaps(
    host: &state::HostWriteRanges,
) -> Vec<(ObjectId, u64, u64, crate::writerproof::OverlapWriter)> {
    let mut ranges = Vec::new();
    for memory in crate::writerproof::memories() {
        for (start, end) in host.of(memory) {
            ranges.extend(
                crate::writerproof::write_overlaps(memory, start, end)
                    .into_iter()
                    .filter(|(_, _, writer)| *writer != crate::writerproof::OverlapWriter::Host)
                    .map(|(offset, last, writer)| (memory, offset, last, writer)),
            );
        }
    }
    ranges
}

impl Layer {
    pub fn report_final_overlaps(&mut self) {
        let host = tables().host_write_ranges_read();
        let ranges = final_overlaps(&host);
        drop(host);
        if ranges.is_empty() {
            return;
        }
        self.warning(overlap_message(
            "host writes overlap device writes by frame end",
            &ranges,
        ));
    }

    pub fn scan_watches(&mut self) {
        let generation = crate::writerproof::generation();
        let mut sweep = crate::watch::scan();
        sweep.merge(crate::hostpointer::scan());
        self.commit_sweep_at(sweep, generation);
    }

    pub fn commit_sweep(&mut self, sweep: crate::watch::Sweep) {
        let generation = crate::writerproof::generation();
        self.commit_sweep_at(sweep, generation);
    }

    fn commit_sweep_at(&mut self, sweep: crate::watch::Sweep, generation: u64) {
        let mut hits: std::collections::BTreeMap<ObjectId, Vec<(u64, u64)>> =
            std::collections::BTreeMap::new();
        for (memory, start, bytes) in sweep.writes() {
            hits.entry(*memory)
                .or_default()
                .push((*start, start.saturating_add(bytes.len() as u64)));
        }
        for (memory, segments) in hits {
            state::sweep_descriptor_writes_shared(memory, &segments);
        }
        let mut attributed = Vec::new();
        let mut owner_cache: std::collections::BTreeMap<ObjectId, Vec<(ObjectId, ResourceSpan)>> =
            std::collections::BTreeMap::new();
        for (memory, start, bytes) in sweep.writes() {
            attribute_segment(*memory, *start, bytes, &mut owner_cache, &mut attributed);
        }
        {
            let mut ranges = tables().host_write_ranges_write();
            for write in &attributed {
                let end = write.memory_offset.saturating_add(write.data.len() as u64);
                ranges.insert(write.memory, write.memory_offset, end);
            }
        }
        let mut notes = Vec::with_capacity(attributed.len().saturating_mul(2));
        for write in &attributed {
            let end = write.memory_offset.saturating_add(write.data.len() as u64);
            notes.push((write.memory, write.memory_offset, end));
            if write.resource != write.memory {
                notes.push((
                    write.resource,
                    write.offset,
                    write.offset.saturating_add(write.data.len() as u64),
                ));
            }
        }
        crate::dirty::note_writes_batch(&notes);
        let mut records = Vec::new();
        let mut span_cache: std::collections::BTreeMap<ObjectId, Vec<(u64, u64)>> =
            std::collections::BTreeMap::new();
        for write in attributed {
            if write.data.is_empty()
                || !self.capturing()
                || self.boundary_taken
                || !self.frame_open
                || !self.captures_frame()
            {
                continue;
            }
            let spans = span_cache
                .entry(write.memory)
                .or_insert_with(|| state::host_descriptor_spans(write.memory));
            for piece in without_descriptor_spans(write, spans) {
                if piece.data.is_empty() {
                    continue;
                }
                self.frame.insert_host(piece.resource);
                self.frame.insert_host(piece.memory);
                let sequence = self.next_sequence();
                records.push(lampas_model::Record::HostWrite(HostWrite {
                    sequence,
                    frame_index: self.frame_index,
                    resource: piece.resource,
                    offset: piece.offset,
                    memory: piece.memory,
                    memory_offset: piece.memory_offset,
                    data: piece.data,
                }));
            }
        }
        self.extend_frame_stream_batch(records);
        if !sweep.uncovered.is_empty() {
            self.warning(
                "host writes could not reach the driver mapping because no live mapping covers them, so the device reads stale content there"
                    .to_owned(),
            );
        }
        if !sweep.writes().is_empty() {
            crate::writerproof::settle_fresh(generation);
        }
    }
}

fn without_descriptor_spans(write: Attributed, spans: &[(u64, u64)]) -> Vec<Attributed> {
    if spans.is_empty() || write.data.is_empty() {
        return vec![write];
    }
    let start = write.memory_offset;
    let end = start.saturating_add(write.data.len() as u64);
    let mut cursor = start;
    let mut pieces: Vec<(u64, u64)> = Vec::new();
    for &(span_start, span_end) in spans {
        if span_end <= cursor {
            continue;
        }
        if span_start >= end {
            break;
        }
        if span_start > cursor {
            pieces.push((cursor, span_start.min(end)));
        }
        cursor = cursor.max(span_end);
        if cursor >= end {
            break;
        }
    }
    if cursor < end {
        pieces.push((cursor, end));
    }
    if pieces.len() == 1 && pieces[0] == (start, end) {
        return vec![write];
    }
    pieces
        .into_iter()
        .filter(|(first, last)| last > first)
        .filter_map(|(first, last)| {
            let lower = usize::try_from(first - start).ok()?;
            let upper = usize::try_from(last - start).ok()?;
            Some(Attributed {
                resource: write.resource,
                offset: write.offset.saturating_add(first - start),
                memory: write.memory,
                memory_offset: first,
                data: write.data[lower..upper].to_vec(),
            })
        })
        .collect()
}

pub fn finish_memory(memory: ObjectId) -> crate::watch::Sweep {
    crate::watch::finish(memory)
}

#[cfg(test)]
mod tests {
    use super::{Attributed, final_overlaps, without_descriptor_spans};
    use crate::state::HostWriteRanges;
    use crate::writerproof::{self, OverlapWriter};
    use lampas_core::ObjectId;

    #[test]
    fn descriptor_heap_writes_are_removed_from_raw_host_writes() {
        let memory = ObjectId::from_raw(0x7f00_3002);
        let resource = ObjectId::from_raw(0x7f00_3003);
        let write = |offset, data: Vec<u8>| Attributed {
            resource,
            offset,
            memory,
            memory_offset: offset,
            data,
        };
        let spans = [(16, 32)];
        let split = without_descriptor_spans(write(0, (0..64).collect()), &spans);
        assert_eq!(split.len(), 2);
        assert_eq!(split[0].memory_offset, 0);
        assert_eq!(split[0].data, (0..16).collect::<Vec<u8>>());
        assert_eq!(split[1].memory_offset, 32);
        assert_eq!(split[1].data, (32..64).collect::<Vec<u8>>());
        let covered = without_descriptor_spans(write(2, vec![1; 23]), &[(0, 16), (16, 32)]);
        assert!(covered.is_empty());
        let untouched = without_descriptor_spans(write(40, vec![7; 8]), &spans);
        assert_eq!(untouched.len(), 1);
        assert_eq!(untouched[0].memory_offset, 40);
    }

    #[test]
    fn final_overlaps_track_current_queue_history_and_clear_at_frame_end() {
        let memory = ObjectId::from_raw(0x7f00_3001);
        let mut host = HostWriteRanges::default();
        host.insert(memory, 0, 16);
        writerproof::note_write_on(Some(1), memory, 0, 16);
        assert_eq!(final_overlaps(&host)[0].3, OverlapWriter::Device);
        writerproof::note_write_on(Some(2), memory, 0, 16);
        assert_eq!(final_overlaps(&host)[0].3, OverlapWriter::Unordered);
        writerproof::finish_frame();
        assert!(final_overlaps(&host).is_empty());
        writerproof::forget(memory);
    }
}
