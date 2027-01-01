use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use godray_core::ObjectId;
use godray_model::vulkan::DescriptorBindingContent;

use crate::layer::state::{RecordingScan, tables};

pub struct SubmitScan {
    pub batch: BTreeSet<u32>,
    pub scans: Arc<BTreeMap<u32, Arc<RecordingScan>>>,
    pub resources: BTreeSet<ObjectId>,
    pub descriptor_sets: Vec<(ObjectId, u32, Arc<Vec<DescriptorBindingContent>>)>,
    pub descriptor_buffers: Vec<DescriptorBufferScan>,
    pub write_generation: u64,
    pub queries: BTreeMap<ObjectId, BTreeSet<u32>>,
    pub indirect: Vec<crate::layer::indirect::IndirectScan>,
    pub instance_pointers: Vec<(ObjectId, u64, u64)>,
    pub dgc_tokens: Vec<crate::layer::state::DgcTokenRange>,
}

pub struct DescriptorBufferScan {
    pub buffer: ObjectId,
    pub offset: u64,
    pub layout: ObjectId,
    pub resolved: Result<crate::layer::state::DescriptorBufferSetResolve, String>,
}

pub fn scans_of(scan: &mut SubmitScan) -> Vec<crate::layer::indirect::IndirectScan> {
    std::mem::take(&mut scan.indirect)
}

pub fn scan_recordings(
    roots: impl IntoIterator<Item = u32>,
) -> Arc<BTreeMap<u32, Arc<RecordingScan>>> {
    let table = tables().recordings_read();
    let mut scans = BTreeMap::new();
    let mut pending: Vec<u32> = roots.into_iter().collect();
    while let Some(recording) = pending.pop() {
        if scans.contains_key(&recording) {
            continue;
        }
        let Some(entry) = table.get(&recording) else {
            continue;
        };
        let scan = crate::layer::state::lock_recording(entry).scan();
        for child in scan.children.iter() {
            if !scans.contains_key(child) {
                pending.push(*child);
            }
        }
        scans.insert(recording, scan);
    }
    Arc::new(scans)
}

fn scan_batch(scans: Arc<BTreeMap<u32, Arc<RecordingScan>>>) -> SubmitScan {
    let batch: BTreeSet<u32> = scans.keys().copied().collect();
    let mut collected = Vec::new();
    let mut sets = BTreeSet::new();
    let mut triplets = BTreeSet::new();
    let mut queries: BTreeMap<ObjectId, BTreeSet<u32>> = BTreeMap::new();
    let mut indirect = Vec::new();
    let mut instance_pointers = Vec::new();
    let mut dgc_tokens = Vec::new();
    for (recording, scan) in scans.iter() {
        collected.extend(scan.resources.iter().copied());
        sets.extend(scan.descriptor_sets.iter().copied());
        triplets.extend(scan.descriptor_buffers.iter().copied());
        instance_pointers.extend(scan.instance_pointers.iter().copied());
        dgc_tokens.extend(scan.dgc_tokens.iter().copied());
        for (pool, indices) in scan.queries.iter() {
            queries
                .entry(*pool)
                .or_default()
                .extend(indices.iter().copied());
        }
        if scan.indirect2.is_empty()
            && scan.range_arrays.is_empty()
            && scan.memory_indirect.is_empty()
            && scan.structured_indirect.is_empty()
        {
            continue;
        }
        let mut range_arrays: Vec<(ObjectId, u64, u64)> = scan
            .range_arrays
            .iter()
            .copied()
            .filter(|(buffer, _, _)| !buffer.is_none())
            .collect();
        range_arrays.sort();
        range_arrays.dedup();
        let dispatches: Vec<(u32, godray_model::vulkan::BufferSlice)> =
            scan.indirect2.iter().copied().collect();
        let memory: Vec<crate::layer::state::MemoryIndirectRequest> =
            scan.memory_indirect.iter().copied().collect();
        let structured: Vec<crate::layer::state::StructuredIndirectRequest> =
            scan.structured_indirect.iter().cloned().collect();
        if !dispatches.is_empty()
            || !range_arrays.is_empty()
            || !memory.is_empty()
            || !structured.is_empty()
        {
            indirect.push(crate::layer::indirect::IndirectScan {
                recording: *recording,
                dispatches,
                range_arrays,
                memory,
                structured,
                reads: BTreeMap::new(),
                memory_reads: BTreeMap::new(),
                structured_layouts: BTreeMap::new(),
                structured_blockers: Vec::new(),
            });
        }
    }
    collected.sort_unstable();
    collected.dedup();
    instance_pointers.sort_unstable();
    instance_pointers.dedup();
    dgc_tokens.sort_unstable();
    dgc_tokens.dedup();
    let mut resources: BTreeSet<ObjectId> = collected.into_iter().collect();
    let write_generation = crate::layer::state::descriptor_write_generation();
    let mut descriptor_sets = Vec::new();
    let mut descriptor_buffers = Vec::new();
    {
        for set in sets {
            if set.is_none() {
                continue;
            }
            let snapshot = {
                let table = tables()
                    .descriptor_sets
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                table
                    .get(&set)
                    .map(|state| (state.generation, state.bindings.clone()))
            };
            if let Some((generation, bindings)) = snapshot {
                let mut used = Vec::new();
                crate::layer::emit::collect_binding_resources(&bindings, &mut used);
                resources.extend(used);
                descriptor_sets.push((set, generation, bindings));
            }
        }
        for (buffer, offset, layout) in triplets {
            let resolved =
                crate::layer::state::resolve_descriptor_buffer_cached(buffer, offset, layout);
            if let Ok(resolution) = &resolved {
                let mut used = Vec::new();
                crate::layer::emit::collect_binding_resources(&resolution.bindings, &mut used);
                resources.extend(used);
            }
            descriptor_buffers.push(DescriptorBufferScan {
                buffer,
                offset,
                layout,
                resolved,
            });
        }
    }
    SubmitScan {
        batch,
        scans,
        resources,
        descriptor_sets,
        descriptor_buffers,
        write_generation,
        queries,
        indirect,
        instance_pointers,
        dgc_tokens,
    }
}

pub fn scan_submit(submits: &[crate::layer::frame::SubmitCapture]) -> SubmitScan {
    let roots: Vec<u32> = submits
        .iter()
        .flat_map(|submit| {
            submit
                .recordings
                .iter()
                .map(|recording| recording.recording)
        })
        .collect();
    scan_batch(scan_recordings(roots))
}

pub fn frame_resource_set(recordings: &BTreeSet<u32>) -> BTreeSet<ObjectId> {
    let scans = scan_recordings(recordings.iter().copied());
    resource_set_of(&scans)
}

pub fn frame_instance_pointers(recordings: &BTreeSet<u32>) -> Vec<(ObjectId, u64, u64)> {
    let scans = scan_recordings(recordings.iter().copied());
    let mut pointers = Vec::new();
    for scan in scans.values() {
        pointers.extend(scan.instance_pointers.iter().copied());
    }
    pointers.sort_unstable();
    pointers.dedup();
    pointers
}

pub fn frame_dgc_tokens(recordings: &BTreeSet<u32>) -> Vec<crate::layer::state::DgcTokenRange> {
    let scans = scan_recordings(recordings.iter().copied());
    let mut tokens = Vec::new();
    for scan in scans.values() {
        tokens.extend(scan.dgc_tokens.iter().copied());
    }
    tokens.sort_unstable();
    tokens.dedup();
    tokens
}

pub fn resource_set_of(scans: &BTreeMap<u32, Arc<RecordingScan>>) -> BTreeSet<ObjectId> {
    let mut used = Vec::new();
    for scan in scans.values() {
        used.extend(scan.resources.iter().copied());
    }
    for set in scans
        .values()
        .flat_map(|scan| scan.descriptor_sets.iter().copied())
        .collect::<BTreeSet<_>>()
    {
        if set.is_none() {
            continue;
        }
        if let Some(bindings) = crate::layer::state::descriptor_bindings(set) {
            crate::layer::emit::collect_binding_resources(&bindings, &mut used);
        }
    }
    for (buffer, offset, layout) in scans
        .values()
        .flat_map(|scan| scan.descriptor_buffers.iter().copied())
        .collect::<BTreeSet<_>>()
    {
        if let Ok(resolved) =
            crate::layer::state::resolve_descriptor_buffer_cached(buffer, offset, layout)
        {
            crate::layer::emit::collect_binding_resources(&resolved.bindings, &mut used);
        }
    }
    used.sort_unstable();
    used.dedup();
    used.into_iter().collect()
}

pub fn merged_queries(recordings: &BTreeSet<u32>) -> BTreeMap<ObjectId, BTreeSet<u32>> {
    let scans = scan_recordings(recordings.iter().copied());
    let mut queries: BTreeMap<ObjectId, BTreeSet<u32>> = BTreeMap::new();
    for scan in scans.values() {
        for (pool, indices) in scan.queries.iter() {
            queries
                .entry(*pool)
                .or_default()
                .extend(indices.iter().copied());
        }
    }
    queries
}

pub fn collect_recording_updates(
    scans: &BTreeMap<u32, Arc<RecordingScan>>,
    recording: u32,
    visited: &mut BTreeSet<u32>,
    updates: &mut Vec<(ObjectId, godray_model::vulkan::SubresourceRange, u32)>,
    transfers: &mut Vec<(ObjectId, Option<u32>, Option<u32>)>,
) {
    if !visited.insert(recording) {
        return;
    }
    let Some(scan) = scans.get(&recording) else {
        return;
    };
    for update in scan.updates.iter() {
        match update {
            crate::layer::state::RecordingUpdate::Layout {
                image,
                range,
                layout,
            } => {
                updates.push((*image, *range, *layout));
            }
            crate::layer::state::RecordingUpdate::Transfer {
                resource,
                source,
                destination,
            } => {
                transfers.push((*resource, *source, *destination));
            }
            crate::layer::state::RecordingUpdate::Execute { recording: child } => {
                collect_recording_updates(scans, *child, visited, updates, transfers);
            }
        }
    }
}

pub struct ResolvedIndirect {
    pub recording: u32,
    pub declarations: Vec<crate::layer::indirect::IndirectDeclaration>,
    pub dispatches: Vec<(u32, godray_model::vulkan::BufferSlice)>,
    pub range_arrays: Vec<(ObjectId, u64, u64)>,
    pub memory: Vec<crate::layer::state::MemoryIndirectRequest>,
    pub layouts: Vec<(u32, godray_model::vulkan::ExecutionLayout)>,
    pub memory_resources: BTreeSet<ObjectId>,
    pub memory_writes: Vec<(ObjectId, u64, u64)>,
    pub blockers: Vec<String>,
}

pub fn resolve_indirect(scans: Vec<crate::layer::indirect::IndirectScan>) -> Vec<ResolvedIndirect> {
    let mut resolved_scans = Vec::new();
    for scan in scans {
        let mut blockers = Vec::new();
        let declarations = crate::layer::indirect::resolve_scan(&scan, &mut blockers);
        let memory = crate::layer::indirect::resolve_memory_indirect(&scan);
        blockers.extend(memory.blockers);
        blockers.extend(scan.structured_blockers);
        let mut resources = memory.resources;
        let mut writes = memory.writes;
        let mut layouts = Vec::with_capacity(scan.structured_layouts.len());
        for (command, layout) in scan.structured_layouts {
            for range in &layout.ranges {
                if range.resource.is_none() {
                    continue;
                }
                resources.insert(range.resource);
                if range.write {
                    let end = if range.size == 0 {
                        u64::MAX
                    } else {
                        range.offset.saturating_add(range.size)
                    };
                    writes.push((range.resource, range.offset, end));
                }
            }
            layouts.push((command, layout));
        }
        resolved_scans.push(ResolvedIndirect {
            recording: scan.recording,
            declarations,
            dispatches: scan.dispatches,
            range_arrays: scan.range_arrays,
            memory: scan.memory,
            layouts,
            memory_resources: resources,
            memory_writes: writes,
            blockers,
        });
    }
    resolved_scans
}
