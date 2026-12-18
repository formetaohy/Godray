use super::*;

#[derive(Default)]
pub(super) struct QueryCapture {
    last_end: BTreeMap<(u32, u32, u32), u32>,
    pending: Vec<PendingResolve>,
    results: Vec<md::QueryResult>,
    seen: BTreeSet<(u32, u32, u32, u32)>,
}

struct PendingResolve {
    resource: u32,
    offset: u64,
    heap: ObjectId,
    query_type: u32,
    counters: u32,
    start_index: u32,
    events: Vec<u32>,
}

pub(super) fn query_counters(query_type: u32) -> u32 {
    match query_type {
        3 => 11,
        10 => 14,
        4..=7 => 2,
        8 => 4,
        _ => 1,
    }
}

fn bytes_per_query(counters: u32) -> Option<usize> {
    usize::try_from(counters).ok()?.checked_mul(8)
}

impl QueryCapture {
    pub(super) fn track_commands(&mut self, commands: &[md::Command], first_event: u32) {
        for (offset, command) in commands.iter().enumerate() {
            let event = first_event.saturating_add(offset as u32);
            match command {
                md::Command::EndQuery {
                    heap,
                    query_type,
                    index,
                } => {
                    self.last_end
                        .insert((heap.raw(), *query_type, *index), event);
                }
                md::Command::ResolveQueryData {
                    heap,
                    query_type,
                    start_index,
                    query_count,
                    destination,
                    destination_offset,
                }
                | md::Command::ResolveQueryDataAsync {
                    heap,
                    query_type,
                    start_index,
                    query_count,
                    destination,
                    destination_offset,
                } => self.record_resolve(
                    destination.raw(),
                    *destination_offset,
                    *heap,
                    *query_type,
                    *start_index,
                    *query_count,
                    event,
                ),
                _ => {}
            }
        }
    }

    fn record_resolve(
        &mut self,
        resource: u32,
        offset: u64,
        heap: ObjectId,
        query_type: u32,
        start_index: u32,
        query_count: u32,
        resolve_event: u32,
    ) {
        let counters = query_counters(query_type);
        if query_count == 0 || counters == 0 {
            return;
        }
        let length = match bytes_per_query(counters)
            .and_then(|bytes| bytes.checked_mul(query_count as usize))
        {
            Some(length) => length as u64,
            None => return,
        };
        self.pending
            .retain(|pending| !(pending.resource == resource && pending.offset == offset));
        let mut events = Vec::with_capacity(query_count as usize);
        for slot in 0..query_count {
            let index = start_index.saturating_add(slot);
            let event = self
                .last_end
                .get(&(heap.raw(), query_type, index))
                .copied()
                .unwrap_or(resolve_event);
            events.push(event);
        }
        self.pending.push(PendingResolve {
            resource,
            offset,
            heap,
            query_type,
            counters,
            start_index,
            events,
        });
        if length == 0 {
            self.pending.pop();
        }
    }

    pub(super) fn capture_map(&mut self, resource: u32, pointer: usize, size: usize) {
        if pointer == 0 || self.pending.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending);
        let mut remaining = Vec::with_capacity(pending.len());
        for item in pending {
            if item.resource != resource {
                remaining.push(item);
                continue;
            }
            let Some(stride) = bytes_per_query(item.counters) else {
                continue;
            };
            let Some(length) = stride.checked_mul(item.events.len()) else {
                continue;
            };
            let Some(end) = item.offset.checked_add(length as u64) else {
                continue;
            };
            if end > size as u64 {
                remaining.push(item);
                continue;
            }
            let bytes = unsafe {
                std::slice::from_raw_parts((pointer as *const u8).add(item.offset as usize), length)
            };
            self.push_bytes(&item, bytes, item.start_index);
        }
        remaining.append(&mut self.pending);
        self.pending = remaining;
    }

    pub(super) fn capture_mapped(&mut self, resources: &BTreeMap<u32, LiveResource>) {
        if self.pending.is_empty() {
            return;
        }
        let ids: BTreeSet<u32> = self.pending.iter().map(|item| item.resource).collect();
        for id in ids {
            let Some(resource) = resources.get(&id) else {
                continue;
            };
            let Some(mapped) = resource.mapped.get(&0) else {
                continue;
            };
            let size = resource.desc.buffer_size().unwrap_or(0);
            let size = usize::try_from(size).unwrap_or(usize::MAX);
            self.capture_map(id, mapped.pointer, size);
        }
    }

    pub(super) fn capture_device_resolve(
        &mut self,
        heap: ObjectId,
        query_type: u32,
        start_index: u32,
        query_count: u32,
        bytes: &[u8],
        fallback_event: u32,
    ) {
        let counters = query_counters(query_type);
        if query_count == 0 || counters == 0 {
            return;
        }
        let Some(stride) = bytes_per_query(counters) else {
            return;
        };
        let Some(length) = stride.checked_mul(query_count as usize) else {
            return;
        };
        if bytes.len() < length {
            return;
        }
        let mut events = Vec::with_capacity(query_count as usize);
        for slot in 0..query_count {
            let index = start_index.saturating_add(slot);
            let event = self
                .last_end
                .get(&(heap.raw(), query_type, index))
                .copied()
                .unwrap_or(fallback_event);
            events.push(event);
        }
        let item = PendingResolve {
            resource: 0,
            offset: 0,
            heap,
            query_type,
            counters,
            start_index,
            events,
        };
        self.push_bytes(&item, &bytes[..length], start_index);
    }

    fn push_bytes(&mut self, item: &PendingResolve, bytes: &[u8], start_index: u32) {
        let stride = bytes_per_query(item.counters).unwrap_or(0);
        if stride == 0 {
            return;
        }
        for (slot, &event) in item.events.iter().enumerate() {
            let begin = slot * stride;
            let end = begin + stride;
            let Some(chunk) = bytes.get(begin..end) else {
                break;
            };
            let values = chunk
                .as_chunks::<8>()
                .0
                .iter()
                .map(|bytes| u64::from_le_bytes(*bytes))
                .collect();
            self.push_result(md::QueryResult {
                heap: item.heap,
                query_type: item.query_type,
                index: start_index.saturating_add(slot as u32),
                event,
                counters: item.counters,
                values,
            });
        }
    }

    pub(super) fn capture_heap_values(
        &mut self,
        heap: ObjectId,
        query_type: u32,
        counters: u32,
        values: &[u64],
    ) {
        if counters == 0 {
            return;
        }
        let counters_usize = counters as usize;
        let count = values.len() / counters_usize;
        for index in 0..count {
            let Some(&event) = self.last_end.get(&(heap.raw(), query_type, index as u32)) else {
                continue;
            };
            let begin = index * counters_usize;
            let slot_values = values[begin..begin + counters_usize].to_vec();
            self.push_result(md::QueryResult {
                heap,
                query_type,
                index: index as u32,
                event,
                counters,
                values: slot_values,
            });
        }
    }

    fn push_result(&mut self, result: md::QueryResult) {
        if result.event == 0 {
            return;
        }
        let key = (
            result.heap.raw(),
            result.query_type,
            result.index,
            result.event,
        );
        if self.seen.insert(key) {
            self.results.push(result);
        }
    }

    pub(super) fn take_results(&mut self) -> Vec<md::QueryResult> {
        std::mem::take(&mut self.results)
    }
}

pub(super) fn capture_query_heaps(
    guard: &mut State,
    capture: &mut QueryCapture,
) -> Result<(), String> {
    struct HeapJob {
        heap_id: ObjectId,
        query_type: u32,
        counters: u32,
        count: u32,
        heap: ID3D12QueryHeap,
        device_inner: usize,
    }
    struct Job {
        heap_id: ObjectId,
        query_type: u32,
        counters: u32,
        count: u32,
        heap: ID3D12QueryHeap,
        readback: ID3D12Resource,
    }
    let mut heap_jobs = Vec::new();
    for live in guard.query_heaps.values() {
        let Some(&query_type) = guard.query_types.get(&live.id.raw()) else {
            continue;
        };
        let counters = query_counters(query_type);
        if live.desc.count == 0 || counters == 0 {
            continue;
        }
        unsafe { raw_add_ref(Interface::as_raw(&live.heap)) };
        let heap = unsafe { ID3D12QueryHeap::from_raw(Interface::as_raw(&live.heap)) };
        heap_jobs.push(HeapJob {
            heap_id: live.id,
            query_type,
            counters,
            count: live.desc.count,
            heap,
            device_inner: live.device_inner,
        });
    }
    if heap_jobs.is_empty() {
        return Ok(());
    }
    let mut grouped: BTreeMap<usize, Vec<Job>> = BTreeMap::new();
    for job in heap_jobs {
        ensure_internal(guard, job.device_inner)?;
        let device =
            unsafe { ManuallyDrop::new(ID3D12Device::from_raw(job.device_inner as *mut c_void)) };
        let total = u64::from(job.count) * u64::from(job.counters) * 8;
        let readback = create_buffer(
            &device,
            md::HeapType::Readback,
            total,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )?;
        grouped.entry(job.device_inner).or_default().push(Job {
            heap_id: job.heap_id,
            query_type: job.query_type,
            counters: job.counters,
            count: job.count,
            heap: job.heap,
            readback,
        });
    }
    for (device_inner, jobs) in grouped {
        {
            let internal = guard
                .internal
                .get_mut(&device_inner)
                .ok_or_else(|| "internal capture state is missing".to_owned())?;
            unsafe { internal.allocator.Reset() }
                .map_err(|error| format!("Reset allocator failed: {error}"))?;
            unsafe {
                internal
                    .list
                    .Reset(&internal.allocator, None::<&ID3D12PipelineState>)
            }
            .map_err(|error| format!("Reset list failed: {error}"))?;
            for job in &jobs {
                unsafe {
                    internal.list.ResolveQueryData(
                        &job.heap,
                        D3D12_QUERY_TYPE(job.query_type as i32),
                        0,
                        job.count,
                        &job.readback,
                        0,
                    )
                };
            }
            unsafe { internal.list.Close() }
                .map_err(|error| format!("Close internal query list failed: {error}"))?;
            let list_raw = Interface::as_raw(&internal.list);
            let queue_raw = Interface::as_raw(&internal.queue);
            unsafe { execute_queue(queue_raw, &[list_raw]) };
            wait_internal_idle(internal)?;
        }
        for job in jobs {
            let size = u64::from(job.count) * u64::from(job.counters) * 8;
            let bytes = unsafe { map_read(Interface::as_raw(&job.readback), size)? };
            let values: Vec<u64> = bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|chunk| u64::from_le_bytes(*chunk))
                .collect();
            capture.capture_heap_values(job.heap_id, job.query_type, job.counters, &values);
        }
    }
    Ok(())
}
