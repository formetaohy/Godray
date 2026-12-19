use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock, RwLock};

use lampas_core::ObjectId;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    Clean,
    Ranges,
    Whole,
}

#[derive(Clone, Default)]
pub struct IntervalMap {
    ranges: BTreeMap<u64, u64>,
    whole: bool,
}

impl IntervalMap {
    pub fn clear(&mut self) {
        self.ranges.clear();
        self.whole = false;
    }

    pub fn is_empty(&self) -> bool {
        !self.whole && self.ranges.is_empty()
    }

    pub fn is_whole(&self) -> bool {
        self.whole
    }

    pub fn coverage(&self) -> Coverage {
        if self.whole {
            Coverage::Whole
        } else if self.ranges.is_empty() {
            Coverage::Clean
        } else {
            Coverage::Ranges
        }
    }

    pub fn insert(&mut self, start: u64, end: u64) {
        if end == u64::MAX {
            self.whole = true;
            self.ranges.clear();
            return;
        }
        if self.whole || end <= start {
            return;
        }
        let mut start = start;
        let mut end = end;
        if let Some((&pred_start, &pred_end)) = self.ranges.range(..=start).next_back()
            && pred_end >= start
        {
            start = pred_start;
            end = end.max(pred_end);
            self.ranges.remove(&pred_start);
        }
        let overlapping: Vec<u64> = self
            .ranges
            .range(start..=end)
            .map(|(&key, _)| key)
            .collect();
        for key in overlapping {
            if let Some(&existing_end) = self.ranges.get(&key) {
                end = end.max(existing_end);
                self.ranges.remove(&key);
            }
        }
        self.ranges.insert(start, end);
    }

    pub fn subtract(&mut self, start: u64, end: u64) {
        if end <= start || self.whole {
            return;
        }
        let mut pieces: Vec<(u64, u64)> = Vec::new();
        if let Some((&pred_start, &pred_end)) = self.ranges.range(..=start).next_back()
            && pred_end > start
        {
            self.ranges.remove(&pred_start);
            if pred_start < start {
                pieces.push((pred_start, start));
            }
            if pred_end > end {
                pieces.push((end, pred_end));
            }
        }
        let overlapping: Vec<(u64, u64)> = self
            .ranges
            .range(start..end)
            .map(|(&key, &value)| (key, value))
            .collect();
        for (key, value) in overlapping {
            self.ranges.remove(&key);
            if value > end {
                pieces.push((end, value));
            }
        }
        for (piece_start, piece_end) in pieces {
            self.ranges.insert(piece_start, piece_end);
        }
    }

    pub fn intersects(&self, start: u64, end: u64) -> bool {
        if end <= start {
            return false;
        }
        if self.whole {
            return true;
        }
        if let Some((_, &pred_end)) = self.ranges.range(..=start).next_back()
            && pred_end > start
        {
            return true;
        }
        self.ranges
            .range(start..end)
            .next()
            .is_some_and(|(&key, _)| key < end)
    }

    pub fn clipped(&self, offset: u64, size: u64) -> Vec<(u64, u64)> {
        let end = offset.saturating_add(size);
        match self.coverage() {
            Coverage::Clean => Vec::new(),
            Coverage::Whole => vec![(offset, size)],
            Coverage::Ranges => {
                let mut out = Vec::new();
                if let Some((&pred_start, &pred_end)) = self.ranges.range(..=offset).next_back()
                    && pred_end > offset
                {
                    let first = pred_start.max(offset);
                    let last = pred_end.min(end);
                    if last > first {
                        out.push((first, last - first));
                    }
                }
                for (&lo, &hi) in self.ranges.range(offset..end) {
                    let first = lo.max(offset);
                    let last = hi.min(end);
                    if last > first {
                        out.push((first, last - first));
                    }
                }
                out
            }
        }
    }

    pub fn ranges(&self) -> Vec<(u64, u64)> {
        self.ranges
            .iter()
            .map(|(&start, &end)| (start, end))
            .collect()
    }
}

#[derive(Clone, Default)]
pub struct DirtyRanges {
    pub map: IntervalMap,
}

impl DirtyRanges {
    pub fn note(&mut self, start: u64, end: u64) {
        self.map.insert(start, end);
    }

    pub fn coverage(&self) -> Coverage {
        self.map.coverage()
    }

    pub fn subtract(&mut self, start: u64, end: u64) {
        self.map.subtract(start, end);
    }

    pub fn clip(&self, offset: u64, size: u64) -> Vec<(u64, u64)> {
        self.map.clipped(offset, size)
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[derive(Default)]
pub struct ImageDirty {
    cells: BTreeSet<(u32, u32, u32)>,
    whole: bool,
}

impl ImageDirty {
    pub fn note(&mut self, aspect: u32, mip_level: u32, array_layer: u32) {
        self.cells.insert((aspect, mip_level, array_layer));
    }

    pub fn dirty(&self, aspect: u32, mip_level: u32, array_layer: u32) -> bool {
        self.whole || self.cells.contains(&(aspect, mip_level, array_layer))
    }

    pub fn consume(&mut self, copied: &BTreeSet<(u32, u32, u32)>, covered: bool) {
        if self.whole {
            if covered {
                self.whole = false;
                self.cells.clear();
            }
            return;
        }
        for cell in copied {
            self.cells.remove(cell);
        }
    }

    pub fn is_clean(&self) -> bool {
        !self.whole && self.cells.is_empty()
    }
}

#[derive(Clone, Copy)]
struct FullStart {
    generation: u64,
    bytes: u64,
}

#[derive(Default)]
pub struct DirtyTracker {
    resources: BTreeMap<ObjectId, DirtyRanges>,
    images: BTreeMap<ObjectId, ImageDirty>,
    unproven: BTreeSet<ObjectId>,
    generations: BTreeMap<ObjectId, u64>,
    clock: u64,
    full_start: BTreeMap<(u32, ObjectId), FullStart>,
}

impl DirtyTracker {
    fn consume_buffer_ranges(&mut self, resource: ObjectId, size: u64) {
        if let Some(dirty) = self.resources.get_mut(&resource) {
            for (start, len) in dirty.clip(0, size) {
                dirty.subtract(start, start.saturating_add(len));
            }
            if dirty.is_empty() {
                self.resources.remove(&resource);
            }
        }
        let Some((memory, offset, _)) = crate::state::binding_of(resource) else {
            return;
        };
        if let Some(dirty) = self.resources.get_mut(&memory) {
            for (start, len) in dirty.clip(offset, size) {
                dirty.subtract(start, start.saturating_add(len));
            }
            if dirty.is_empty() {
                self.resources.remove(&memory);
            }
        }
    }

    fn touch(&mut self, resource: ObjectId) {
        if resource.is_none() {
            return;
        }
        self.clock = self.clock.saturating_add(1);
        self.generations.insert(resource, self.clock);
    }

    fn generation_locked(&self, resource: ObjectId) -> u64 {
        let direct = self.generations.get(&resource).copied().unwrap_or(0);
        let bound = crate::state::binding_of(resource)
            .and_then(|(memory, _, _)| self.generations.get(&memory).copied())
            .unwrap_or(0);
        direct.max(bound)
    }

    pub fn note(&mut self, resource: ObjectId, start: u64, end: u64) {
        if resource.is_none() {
            return;
        }
        self.touch(resource);
        self.resources.entry(resource).or_default().note(start, end);
    }

    pub fn note_whole(&mut self, resource: ObjectId) {
        self.note(resource, 0, u64::MAX);
    }

    pub fn note_image_cell(
        &mut self,
        resource: ObjectId,
        aspect: u32,
        mip_level: u32,
        array_layer: u32,
    ) {
        if resource.is_none() {
            return;
        }
        self.touch(resource);
        self.images
            .entry(resource)
            .or_default()
            .note(aspect, mip_level, array_layer);
    }

    pub fn note_image_whole(&mut self, resource: ObjectId) {
        if resource.is_none() {
            return;
        }
        self.touch(resource);
        self.images.entry(resource).or_default().whole = true;
    }

    pub fn image_cell_dirty(
        &self,
        resource: ObjectId,
        aspect: u32,
        mip_level: u32,
        array_layer: u32,
    ) -> bool {
        self.images
            .get(&resource)
            .is_some_and(|entry| entry.dirty(aspect, mip_level, array_layer))
    }

    pub fn consume_image(
        &mut self,
        resource: ObjectId,
        copied: &BTreeSet<(u32, u32, u32)>,
        covered: bool,
    ) {
        let remove = {
            let Some(entry) = self.images.get_mut(&resource) else {
                return;
            };
            entry.consume(copied, covered);
            entry.is_clean()
        };
        if remove {
            self.images.remove(&resource);
        }
    }

    pub fn break_proof(&mut self, resource: ObjectId) {
        if !resource.is_none() {
            self.unproven.insert(resource);
        }
    }

    pub fn consume_ranges(&mut self, resource: ObjectId, ranges: &[(u64, u64)]) {
        let Some(entry) = self.resources.get_mut(&resource) else {
            return;
        };
        if entry.map.is_whole() {
            return;
        }
        for &(start, end) in ranges {
            entry.subtract(start, end);
        }
        if entry.is_empty() {
            self.resources.remove(&resource);
        }
    }

    pub fn claim_ranges(&mut self, resource: ObjectId, ranges: &[(u64, u64)]) -> DirtyClaim {
        self.consume_ranges(resource, ranges);
        DirtyClaim {
            payload: ClaimPayload::Ranges {
                resource,
                ranges: ranges.to_vec(),
            },
            committed: false,
        }
    }

    pub fn claim_image(
        &mut self,
        resource: ObjectId,
        copied: &BTreeSet<(u32, u32, u32)>,
        covered: bool,
    ) -> DirtyClaim {
        let restore_whole = self
            .images
            .get(&resource)
            .is_some_and(|entry| entry.whole && covered);
        self.consume_image(resource, copied, covered);
        DirtyClaim {
            payload: ClaimPayload::Image {
                resource,
                cells: copied.iter().copied().collect(),
                restore_whole,
            },
            committed: false,
        }
    }

    pub fn forget(&mut self, resource: ObjectId) {
        self.resources.remove(&resource);
        self.images.remove(&resource);
        self.unproven.remove(&resource);
    }

    pub fn dirty(&self, resource: ObjectId) -> Option<&DirtyRanges> {
        self.resources.get(&resource)
    }

    pub fn is_unproven(&self, resource: ObjectId) -> bool {
        self.unproven.contains(&resource)
    }
}

enum ClaimPayload {
    Ranges {
        resource: ObjectId,
        ranges: Vec<(u64, u64)>,
    },
    Image {
        resource: ObjectId,
        cells: Vec<(u32, u32, u32)>,
        restore_whole: bool,
    },
}

pub struct DirtyClaim {
    payload: ClaimPayload,
    committed: bool,
}

impl DirtyClaim {
    pub fn commit(mut self) {
        self.committed = true;
    }
}

fn rollback_payload(tracker: &mut DirtyTracker, payload: &ClaimPayload) {
    match payload {
        ClaimPayload::Ranges { resource, ranges } => {
            for &(start, end) in ranges {
                tracker.note(*resource, start, end);
            }
        }
        ClaimPayload::Image {
            resource,
            cells,
            restore_whole,
        } => {
            if *restore_whole {
                tracker.note_image_whole(*resource);
            }
            for &(aspect, mip_level, array_layer) in cells {
                tracker.note_image_cell(*resource, aspect, mip_level, array_layer);
            }
        }
    }
}

impl Drop for DirtyClaim {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        rollback_payload(&mut tracker_write(), &self.payload);
    }
}

fn tracker() -> &'static RwLock<DirtyTracker> {
    static TRACKER: OnceLock<RwLock<DirtyTracker>> = OnceLock::new();
    TRACKER.get_or_init(|| RwLock::new(DirtyTracker::default()))
}

fn tracker_write() -> std::sync::RwLockWriteGuard<'static, DirtyTracker> {
    tracker()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn tracker_read() -> std::sync::RwLockReadGuard<'static, DirtyTracker> {
    tracker()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn note_writes_batch(writes: &[(ObjectId, u64, u64)]) {
    let mut tracker = tracker_write();
    for (resource, start, end) in writes {
        tracker.note(*resource, *start, *end);
    }
}

pub fn image_cell_dirty(resource: ObjectId, aspect: u32, mip_level: u32, array_layer: u32) -> bool {
    tracker_read().image_cell_dirty(resource, aspect, mip_level, array_layer)
}

pub fn claim_image_copy(
    resource: ObjectId,
    copied: &BTreeSet<(u32, u32, u32)>,
    covered: bool,
) -> DirtyClaim {
    tracker_write().claim_image(resource, copied, covered)
}

pub fn break_proof(resource: ObjectId) {
    tracker_write().break_proof(resource);
}

pub fn claim_memory_ranges(resource: ObjectId, ranges: &[(u64, u64)]) -> DirtyClaim {
    tracker_write().claim_ranges(resource, ranges)
}

pub fn forget_resource(resource: ObjectId) {
    tracker_write().forget(resource);
    baselines()
        .write()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&resource);
}

pub fn generation(resource: ObjectId) -> u64 {
    tracker_read().generation_locked(resource)
}

pub fn start_captured(resource: ObjectId, frame: u32) -> bool {
    tracker_read().full_start.contains_key(&(frame, resource))
}

pub fn start_bytes(resource: ObjectId, frame: u32) -> Option<u64> {
    tracker_read()
        .full_start
        .get(&(frame, resource))
        .map(|entry| entry.bytes)
}

pub fn sparse_ranges(resource: ObjectId, size: u64, frame: u32) -> Option<Vec<(u64, u64)>> {
    let tracker = tracker_read();
    if !tracker.full_start.contains_key(&(frame, resource))
        || tracker.is_unproven(resource)
        || size == 0
    {
        return None;
    }
    let mut ranges = Vec::new();
    if let Some(direct) = tracker.dirty(resource) {
        match direct.coverage() {
            Coverage::Clean => {}
            Coverage::Whole => return None,
            Coverage::Ranges => ranges.extend(direct.clip(0, size)),
        }
    }
    if let Some((memory, offset, _)) = crate::state::binding_of(resource) {
        if crate::writerproof::poisoned(memory) {
            return None;
        }
        if let Some(dirty) = tracker.dirty(memory) {
            match dirty.coverage() {
                Coverage::Clean => {}
                Coverage::Whole => return None,
                Coverage::Ranges => {
                    for (start, len) in dirty.clip(offset, size) {
                        let relative = start.saturating_sub(offset);
                        if relative < size {
                            ranges.push((relative, len.min(size - relative)));
                        }
                    }
                }
            }
        }
    }
    let merged = aligned_segments(
        ranges,
        0,
        size,
        lampas_model::vulkan::manifest::DEDUP_BLOCK_BYTES,
    );
    (!merged.is_empty()).then_some(merged)
}

pub fn consume_buffer(resource: ObjectId, size: u64) {
    tracker_write().consume_buffer_ranges(resource, size);
}

pub fn mark_full_start(frame: u32, resource: ObjectId, generation: u64, bytes: u64) {
    tracker_write()
        .full_start
        .insert((frame, resource), FullStart { generation, bytes });
}

pub fn start_reuses(resource: ObjectId, frame: u32) -> bool {
    let tracker = tracker_read();
    if tracker.is_unproven(resource) {
        return false;
    }
    if crate::state::binding_of(resource)
        .is_some_and(|(memory, _, _)| crate::writerproof::poisoned(memory))
    {
        return false;
    }
    tracker
        .full_start
        .get(&(frame, resource))
        .is_some_and(|entry| entry.generation == tracker.generation_locked(resource))
}

pub fn clear_full_start() {
    tracker_write().full_start.clear();
}

pub fn reset() {
    *tracker_write() = DirtyTracker::default();
    baselines()
        .write()
        .unwrap_or_else(|p| p.into_inner())
        .clear();
    crate::sparse::reset_attribution();
}

fn collect_shader_targets(
    scans: &BTreeMap<u32, Arc<crate::state::RecordingScan>>,
) -> BTreeSet<ObjectId> {
    let mut sets = BTreeSet::new();
    let mut triplets = BTreeSet::new();
    let mut pushed = Vec::new();
    let mut targets = BTreeSet::new();
    let mut any = false;
    let mut conservative = false;
    for scan in scans.values() {
        any |= scan.shader_writes;
        conservative |= scan.conservative_shader_writes;
        sets.extend(scan.descriptor_sets.iter().copied());
        triplets.extend(scan.descriptor_buffers.iter().copied());
        pushed.extend(scan.pushed_descriptors.iter().cloned());
        targets.extend(scan.storage_targets.iter().copied());
    }
    if !any {
        return BTreeSet::new();
    }
    if !conservative {
        return targets;
    }
    crate::emit::collect_storage_targets(&pushed, &mut targets);
    for set in sets {
        if set.is_none() {
            continue;
        }
        if let Some(bindings) = crate::state::descriptor_bindings(set) {
            crate::emit::collect_storage_targets(&bindings, &mut targets);
        }
    }
    for (buffer, offset, layout) in triplets {
        if let Ok(resolved) = crate::state::resolve_descriptor_buffer_cached(buffer, offset, layout)
        {
            crate::emit::collect_storage_targets(&resolved.bindings, &mut targets);
        }
    }
    targets
}

pub fn note_scan_writes(scans: &BTreeMap<u32, Arc<crate::state::RecordingScan>>, queue: usize) {
    let mut sink = MemoryWriteSink::journal_on(queue);
    let mut shader_writes = false;
    for scan in scans.values() {
        shader_writes |= scan.shader_writes;
        for note in scan.transfer_writes.iter() {
            match note {
                crate::state::WriteNote::Bytes {
                    resource,
                    start,
                    end,
                } => translate_write(&mut sink, *resource, *start, *end),
                crate::state::WriteNote::ImageCells { resource, range } => {
                    translate_image_write(&mut sink, *resource, range);
                }
            }
        }
    }
    if shader_writes {
        crate::writerproof::note_shader_writes();
    }
    for resource in collect_shader_targets(scans) {
        translate_write(&mut sink, resource, 0, u64::MAX);
    }
}

pub fn merge_scan_writes(scans: &BTreeMap<u32, Arc<crate::state::RecordingScan>>) {
    let mut tracker = tracker_write();
    let mut shader_writes = false;
    for scan in scans.values() {
        for note in scan.transfer_writes.iter() {
            match note {
                crate::state::WriteNote::Bytes {
                    resource,
                    start,
                    end,
                } => tracker.note(*resource, *start, *end),
                crate::state::WriteNote::ImageCells { resource, range } => {
                    note_image_cells(&mut tracker, *resource, range);
                }
            }
        }
        shader_writes |= scan.shader_writes;
    }
    if !shader_writes {
        return;
    }
    for resource in collect_shader_targets(scans) {
        note_whole_resource(&mut tracker, resource);
    }
}

fn note_whole_resource(tracker: &mut DirtyTracker, resource: ObjectId) {
    let entry = crate::state::tables()
        .resources_read()
        .get(&resource)
        .cloned();
    match entry {
        Some(crate::state::ResourceEntry::Image { sparse, .. }) => {
            if !sparse {
                tracker.note_image_whole(resource);
            }
        }
        Some(crate::state::ResourceEntry::Buffer { sparse, .. }) => {
            if !sparse {
                tracker.note_whole(resource);
            }
        }
        _ => {
            tracker.note_whole(resource);
        }
    }
    let mut sink = MemoryWriteSink::dirty_only(tracker);
    translate_write(&mut sink, resource, 0, u64::MAX);
}

fn image_geometry(resource: ObjectId) -> Option<(u32, u32, [u32; 3], bool)> {
    match crate::state::tables().resources_read().get(&resource) {
        Some(crate::state::ResourceEntry::Image {
            mip_levels,
            array_layers,
            extent,
            sparse,
            ..
        }) => Some((*mip_levels, *array_layers, *extent, *sparse)),
        _ => None,
    }
}

fn aspect_ordinals_of(mask: u32) -> Vec<u32> {
    let mut ordinals = Vec::new();
    for (bit, ordinal) in [
        (lampas_model::vulkan::layout::ASPECT_COLOR, 0u32),
        (lampas_model::vulkan::layout::ASPECT_DEPTH, 1),
        (lampas_model::vulkan::layout::ASPECT_STENCIL, 2),
        (lampas_model::vulkan::layout::ASPECT_PLANE_0, 3),
        (lampas_model::vulkan::layout::ASPECT_PLANE_1, 4),
        (lampas_model::vulkan::layout::ASPECT_PLANE_2, 5),
    ] {
        if mask & bit != 0 {
            ordinals.push(ordinal);
        }
    }
    ordinals
}

fn aspect_bit_of_ordinal(ordinal: u32) -> u32 {
    match ordinal {
        0 => lampas_model::vulkan::layout::ASPECT_COLOR,
        1 => lampas_model::vulkan::layout::ASPECT_DEPTH,
        2 => lampas_model::vulkan::layout::ASPECT_STENCIL,
        3 => lampas_model::vulkan::layout::ASPECT_PLANE_0,
        4 => lampas_model::vulkan::layout::ASPECT_PLANE_1,
        _ => lampas_model::vulkan::layout::ASPECT_PLANE_2,
    }
}

fn cells_of_range(
    resource: ObjectId,
    range: &lampas_model::vulkan::SubresourceRange,
) -> Vec<(u32, u32, u32)> {
    let Some((mip_levels, array_layers, _, _)) = image_geometry(resource) else {
        return Vec::new();
    };
    let mip_end = if range.level_count == lampas_model::vulkan::layout::REMAINING_MIP_LEVELS {
        mip_levels
    } else {
        range
            .base_mip_level
            .saturating_add(range.level_count)
            .min(mip_levels)
    };
    let layer_end = if range.layer_count == lampas_model::vulkan::layout::REMAINING_ARRAY_LAYERS {
        array_layers
    } else {
        range
            .base_array_layer
            .saturating_add(range.layer_count)
            .min(array_layers)
    };
    let mut cells = Vec::new();
    for aspect in aspect_ordinals_of(range.aspect) {
        for mip_level in range.base_mip_level..mip_end {
            for array_layer in range.base_array_layer..layer_end {
                cells.push((aspect, mip_level, array_layer));
            }
        }
    }
    cells
}

fn note_image_cells(
    tracker: &mut DirtyTracker,
    resource: ObjectId,
    range: &lampas_model::vulkan::SubresourceRange,
) {
    let Some((_, _, _, sparse)) = image_geometry(resource) else {
        tracker.note_image_whole(resource);
        return;
    };
    if sparse {
        return;
    }
    for &(aspect, mip_level, array_layer) in &cells_of_range(resource, range) {
        tracker.note_image_cell(resource, aspect, mip_level, array_layer);
    }
}

pub struct MemoryWriteSink<'a> {
    pub tracker: Option<&'a mut DirtyTracker>,
    pub journal: bool,
    pub queue: Option<usize>,
}

impl<'a> MemoryWriteSink<'a> {
    pub fn both(tracker: &'a mut DirtyTracker) -> Self {
        Self {
            tracker: Some(tracker),
            journal: true,
            queue: None,
        }
    }

    pub fn dirty_only(tracker: &'a mut DirtyTracker) -> Self {
        Self {
            tracker: Some(tracker),
            journal: false,
            queue: None,
        }
    }

    pub fn journal_on(queue: usize) -> Self {
        Self {
            tracker: None,
            journal: true,
            queue: Some(queue),
        }
    }

    fn note(&mut self, memory: ObjectId, start: u64, end: u64) {
        if end <= start || memory.is_none() {
            return;
        }
        let mut targets = Vec::with_capacity(1 + 2);
        targets.push((memory, u64::MAX));
        targets.extend(crate::hostpointer::aliases(memory));
        for (target, limit) in targets {
            let last = end.min(limit);
            if last <= start {
                continue;
            }
            if let Some(tracker) = self.tracker.as_deref_mut() {
                tracker.note(target, start, last);
                if target != memory {
                    let owners = crate::state::tables()
                        .memory_owners_read()
                        .get(&target)
                        .cloned()
                        .unwrap_or_default();
                    for owner in owners {
                        tracker.note(owner.resource, 0, u64::MAX);
                    }
                }
            }
            if self.journal {
                crate::writerproof::note_write_on(self.queue, target, start, last);
            }
        }
    }
}

pub fn translate_image_write(
    sink: &mut MemoryWriteSink<'_>,
    resource: ObjectId,
    range: &lampas_model::vulkan::SubresourceRange,
) {
    let Some((mip_levels, _, _, sparse)) = image_geometry(resource) else {
        return;
    };
    if !sparse {
        translate_write(sink, resource, 0, u64::MAX);
        return;
    }
    let whole = range.level_count == lampas_model::vulkan::layout::REMAINING_MIP_LEVELS
        && range.layer_count == lampas_model::vulkan::layout::REMAINING_ARRAY_LAYERS
        && range.aspect == u32::MAX;
    if whole {
        translate_write(sink, resource, 0, u64::MAX);
        return;
    }
    let Some(attribution) = crate::sparse::attribution_of(resource) else {
        return;
    };
    if attribution.geometry_missing {
        for memory in attribution.memories() {
            sink.note(memory, 0, u64::MAX);
        }
        return;
    }
    let keys: BTreeSet<u32> = cells_of_range(resource, range)
        .iter()
        .map(|&(aspect, mip_level, array_layer)| {
            aspect_bit_of_ordinal(aspect) | (mip_level << 8) | (array_layer << 20)
        })
        .collect();
    for (memory, first, last) in attribution.cell_ranges(&keys, mip_levels) {
        sink.note(memory, first, last);
    }
}

pub fn translate_write(sink: &mut MemoryWriteSink<'_>, resource: ObjectId, start: u64, end: u64) {
    let Some((memory, offset, size)) = crate::state::binding_of(resource) else {
        let Some(attribution) = crate::sparse::attribution_of(resource) else {
            return;
        };
        if attribution.geometry_missing {
            for memory in attribution.memories() {
                sink.note(memory, 0, u64::MAX);
            }
            return;
        }
        let ranges = if end == u64::MAX {
            attribution.whole_ranges()
        } else {
            attribution.write_ranges(start, end)
        };
        for (memory, first, last) in ranges {
            sink.note(memory, first, last);
        }
        return;
    };
    if end == u64::MAX {
        sink.note(memory, offset, offset.saturating_add(size));
        return;
    }
    let last = end.min(size);
    let first = start.min(last);
    if last > first {
        sink.note(
            memory,
            offset.saturating_add(first),
            offset.saturating_add(last),
        );
    }
}

pub fn note_image_write(resource: ObjectId, range: &lampas_model::vulkan::SubresourceRange) {
    if resource.is_none() {
        return;
    }
    let mut tracker = tracker_write();
    note_image_cells(&mut tracker, resource, range);
    let mut sink = MemoryWriteSink::both(&mut tracker);
    translate_image_write(&mut sink, resource, range);
}

pub fn translate_scan_writes(scans: &BTreeMap<u32, Arc<crate::state::RecordingScan>>) {
    let mut tracker = tracker_write();
    let mut sink = MemoryWriteSink::dirty_only(&mut tracker);
    for scan in scans.values() {
        for note in scan.transfer_writes.iter() {
            match note {
                crate::state::WriteNote::Bytes {
                    resource,
                    start,
                    end,
                } => translate_write(&mut sink, *resource, *start, *end),
                crate::state::WriteNote::ImageCells { resource, range } => {
                    translate_image_write(&mut sink, *resource, range);
                }
            }
        }
    }
}

pub enum Clip {
    Skip,
    Full,
    Partial(Vec<(u64, u64)>),
}

pub fn clip_ranges(resource: ObjectId, offset: u64, size: u64) -> Clip {
    let tracker = tracker_read();
    if tracker.is_unproven(resource) {
        return Clip::Full;
    }
    if crate::state::binding_of(resource)
        .is_some_and(|(memory, _, _)| crate::writerproof::poisoned(memory))
    {
        return Clip::Full;
    }
    if offset != 0 || !baseline_buffer_covers(resource, size) {
        return Clip::Full;
    }
    let Some(dirty) = tracker.dirty(resource) else {
        return Clip::Skip;
    };
    match dirty.coverage() {
        Coverage::Clean => Clip::Skip,
        Coverage::Whole => Clip::Full,
        Coverage::Ranges => {
            let clipped = dirty.clip(offset, size);
            if clipped.is_empty() {
                return Clip::Skip;
            }
            clip_of(
                aligned_segments(
                    clipped,
                    offset,
                    size,
                    lampas_model::vulkan::manifest::DEDUP_BLOCK_BYTES,
                ),
                offset,
                size,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct BaselineSpan {
    pub len: u64,
    pub key: crate::dedup::KeyToken,
}

pub struct KeyCoverage {
    base: u64,
    spans: BTreeMap<u64, BaselineSpan>,
}

impl Default for KeyCoverage {
    fn default() -> Self {
        Self::new(0)
    }
}

impl KeyCoverage {
    fn new(base: u64) -> Self {
        Self {
            base,
            spans: BTreeMap::new(),
        }
    }

    fn remove_overlapping(&mut self, start: u64, end: u64) {
        let overlapping: Vec<u64> = self
            .spans
            .range(..end)
            .filter(|(span_start, span)| {
                **span_start < end && span_start.saturating_add(span.len) > start
            })
            .map(|(span_start, _)| *span_start)
            .collect();
        for span_start in overlapping {
            self.spans.remove(&span_start);
        }
    }

    fn insert(&mut self, start: u64, len: u64, key: crate::dedup::KeyToken) {
        let end = start.saturating_add(len);
        if end <= start {
            return;
        }
        self.remove_overlapping(start, end);
        self.spans.insert(start, BaselineSpan { len, key });
    }

    fn trim(&mut self, start: u64, end: u64) {
        if end <= start {
            return;
        }
        self.remove_overlapping(start, end);
    }

    fn covers(&self, start: u64, end: u64) -> bool {
        if end <= start {
            return true;
        }
        if start < self.base {
            return false;
        }
        let mut cursor = start;
        while cursor < end {
            let Some((&span_start, span)) = self.spans.range(..=cursor).next_back() else {
                return false;
            };
            if span_start != cursor {
                return false;
            }
            cursor = span_start.saturating_add(span.len);
        }
        cursor == end
    }

    fn pieces(&self, start: u64, end: u64) -> Vec<BaselineSpan> {
        if !self.covers(start, end) {
            return Vec::new();
        }
        let mut pieces = Vec::new();
        let mut cursor = start;
        while cursor < end {
            let Some((&span_start, span)) = self.spans.range(..=cursor).next_back() else {
                return Vec::new();
            };
            pieces.push(*span);
            cursor = span_start.saturating_add(span.len);
        }
        pieces
    }

    fn clear(&mut self) {
        self.spans.clear();
    }

    fn trim_absolute(&mut self, start: u64, end: u64) {
        let start = start.max(self.base);
        if end > start {
            self.trim(start, end);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum BaselineId {
    Buffer,
    Memory(u64),
    Image((u32, u32, u32, u32)),
}

#[derive(Default)]
pub struct ResourceBaseline {
    buffer: KeyCoverage,
    memory: BTreeMap<u64, KeyCoverage>,
    image_layers: BTreeMap<(u32, u32, u32, u32), KeyCoverage>,
    versions: BTreeMap<BaselineId, u64>,
}

impl ResourceBaseline {
    fn admit(&mut self, id: BaselineId, version: u64) -> bool {
        match self.versions.get(&id) {
            Some(&current) if version < current => false,
            _ => {
                self.versions.insert(id, version);
                true
            }
        }
    }
}

fn baselines() -> &'static RwLock<BTreeMap<ObjectId, ResourceBaseline>> {
    static BASELINES: OnceLock<RwLock<BTreeMap<ObjectId, ResourceBaseline>>> = OnceLock::new();
    BASELINES.get_or_init(|| RwLock::new(BTreeMap::new()))
}

pub fn baseline_buffer_covers(resource: ObjectId, size: u64) -> bool {
    if size == 0 {
        return true;
    }
    baselines()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&resource)
        .is_some_and(|baseline| baseline.buffer.covers(0, size))
}

pub fn baseline_buffer_keys(resource: ObjectId, start: u64, end: u64) -> Vec<BaselineSpan> {
    baselines()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&resource)
        .map(|baseline| baseline.buffer.pieces(start, end))
        .unwrap_or_default()
}

pub fn insert_buffer_key(
    resource: ObjectId,
    start: u64,
    len: u64,
    key: crate::dedup::KeyToken,
    version: u64,
) {
    let mut table = baselines()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let baseline = table.entry(resource).or_default();
    if baseline.admit(BaselineId::Buffer, version) {
        baseline.buffer.insert(start, len, key);
    }
}

pub fn clear_buffer_baseline(resource: ObjectId, version: u64) {
    if let Some(baseline) = baselines()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&resource)
        && baseline.admit(BaselineId::Buffer, version)
    {
        baseline.buffer.clear();
    }
}

pub fn baseline_memory_covers(resource: ObjectId, base: u64, size: u64) -> bool {
    if size == 0 {
        return true;
    }
    baselines()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&resource)
        .and_then(|baseline| baseline.memory.get(&base))
        .is_some_and(|coverage| coverage.covers(base, base.saturating_add(size)))
}

pub fn baseline_memory_keys(
    resource: ObjectId,
    base: u64,
    start: u64,
    end: u64,
) -> Vec<BaselineSpan> {
    baselines()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&resource)
        .and_then(|baseline| baseline.memory.get(&base))
        .map(|coverage| coverage.pieces(start, end))
        .unwrap_or_default()
}

pub fn trim_memory_baseline(resource: ObjectId, ranges: &[(u64, u64)]) {
    if ranges.is_empty() {
        return;
    }
    let mut table = baselines()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(baseline) = table.get_mut(&resource) else {
        return;
    };
    for coverage in baseline.memory.values_mut() {
        for &(start, end) in ranges {
            coverage.trim_absolute(start, end);
        }
    }
}

pub fn insert_memory_key(
    resource: ObjectId,
    base: u64,
    start: u64,
    len: u64,
    key: crate::dedup::KeyToken,
    version: u64,
) {
    let mut table = baselines()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let baseline = table.entry(resource).or_default();
    if !baseline.admit(BaselineId::Memory(base), version) {
        return;
    }
    let coverage = baseline
        .memory
        .entry(base)
        .or_insert_with(|| KeyCoverage::new(base));
    coverage.insert(start, len, key);
}

pub fn clear_memory_baseline(resource: ObjectId, base: u64, size: u64, version: u64) {
    let mut table = baselines()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(baseline) = table.get_mut(&resource)
        && baseline.admit(BaselineId::Memory(base), version)
    {
        if let Some(coverage) = baseline.memory.get_mut(&base) {
            coverage.trim_absolute(base, base.saturating_add(size));
        }
        baseline
            .memory
            .retain(|_, coverage| !coverage.spans.is_empty());
    }
}

pub fn baseline_image_layer(
    resource: ObjectId,
    key: (u32, u32, u32, u32),
) -> Option<Vec<BaselineSpan>> {
    let table = baselines()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let coverage = table.get(&resource)?.image_layers.get(&key)?;
    Some(coverage.pieces(0, coverage_end(coverage)?))
}

fn coverage_end(coverage: &KeyCoverage) -> Option<u64> {
    coverage
        .spans
        .last_key_value()
        .map(|(start, span)| start.saturating_add(span.len))
}

pub fn baseline_covers_image_layer(resource: ObjectId, key: (u32, u32, u32, u32)) -> bool {
    baselines()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&resource)
        .is_some_and(|baseline| baseline.image_layers.contains_key(&key))
}

pub fn insert_image_key(
    resource: ObjectId,
    key: (u32, u32, u32, u32),
    start: u64,
    len: u64,
    dedup: crate::dedup::KeyToken,
    version: u64,
) {
    let mut table = baselines()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let baseline = table.entry(resource).or_default();
    if !baseline.admit(BaselineId::Image(key), version) {
        return;
    }
    baseline
        .image_layers
        .entry(key)
        .or_insert_with(|| KeyCoverage::new(0))
        .insert(start, len, dedup);
}

pub fn clear_image_layer(resource: ObjectId, key: (u32, u32, u32, u32), version: u64) {
    if let Some(baseline) = baselines()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&resource)
        && baseline.admit(BaselineId::Image(key), version)
    {
        baseline.image_layers.remove(&key);
    }
}

pub fn retain_image_layers(
    resource: ObjectId,
    keep: &BTreeSet<(u32, u32, u32, u32)>,
    version: u64,
) {
    let mut table = baselines()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(baseline) = table.get_mut(&resource)
        && !keep.is_empty()
    {
        for key in baseline.image_layers.keys().copied().collect::<Vec<_>>() {
            if !keep.contains(&key) && baseline.admit(BaselineId::Image(key), version) {
                baseline.image_layers.remove(&key);
            }
        }
    }
}

fn aligned_segments(
    mut ranges: Vec<(u64, u64)>,
    offset: u64,
    size: u64,
    align: u64,
) -> Vec<(u64, u64)> {
    let end_bound = offset.saturating_add(size);
    crate::sparse::merge_ranges(&mut ranges);
    let aligned: Vec<(u64, u64)> = ranges
        .iter()
        .map(|&(start, length)| {
            let end = start.saturating_add(length);
            let aligned_start =
                offset.saturating_add((start.saturating_sub(offset)) & !(align - 1));
            let aligned_end = offset.saturating_add(
                (end.saturating_sub(offset).saturating_add(align - 1)) & !(align - 1),
            );
            let first = aligned_start.max(offset);
            let last = aligned_end.min(end_bound);
            (first, last.saturating_sub(first))
        })
        .collect();
    let mut merged = aligned;
    crate::sparse::merge_ranges(&mut merged);
    merged
}

fn clip_of(merged: Vec<(u64, u64)>, offset: u64, size: u64) -> Clip {
    let kind = if merged.is_empty() {
        "skip"
    } else if merged.len() == 1 && merged[0] == (offset, size) {
        "full"
    } else {
        "partial"
    };
    if std::env::var_os("LAMPAS_CLIP_TRACE").is_some() {
        eprintln!(
            "cliptrace {kind} offset={offset} size={size} spans={}",
            merged.len()
        );
    }
    if merged.is_empty() {
        return Clip::Skip;
    }
    if merged.len() == 1 && merged[0] == (offset, size) {
        Clip::Full
    } else {
        Clip::Partial(merged)
    }
}

pub fn clip_memory(resource: ObjectId, range_offset: u64, size: u64) -> Clip {
    let trace = std::env::var_os("LAMPAS_CLIP_TRACE").is_some();
    let tracker = tracker_read();
    if tracker.is_unproven(resource) || crate::writerproof::poisoned(resource) {
        if trace {
            eprintln!("cliptrace memory#{resource} full-reason=proof");
        }
        return Clip::Full;
    }
    let mut need: Vec<(u64, u64)> = Vec::new();
    if let Some(dirty) = tracker.dirty(resource) {
        match dirty.coverage() {
            Coverage::Whole => {
                if trace {
                    eprintln!("cliptrace memory#{resource} full-reason=whole");
                }
                return Clip::Full;
            }
            Coverage::Ranges => need.extend(dirty.clip(range_offset, size)),
            Coverage::Clean => {}
        }
    }
    drop(tracker);
    if !baseline_memory_covers(resource, range_offset, size) {
        if trace {
            eprintln!("cliptrace memory#{resource} full-reason=baseline");
        }
        return Clip::Full;
    }
    if trace {
        eprintln!(
            "cliptrace memory#{resource} baseline=full needspans={}",
            need.len()
        );
    }
    clip_of(
        aligned_segments(
            need,
            range_offset,
            size,
            lampas_model::vulkan::manifest::DEDUP_BLOCK_BYTES,
        ),
        range_offset,
        size,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    const WINDOW: u64 = lampas_model::vulkan::manifest::DEDUP_BLOCK_BYTES;

    fn resource() -> ObjectId {
        static NEXT: AtomicU32 = AtomicU32::new(1_000_000);
        ObjectId::from_raw(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    fn key(byte: u8) -> crate::dedup::KeyToken {
        let token = crate::dedup::allocate_token();
        crate::dedup::publish_key(token, [byte; 16]);
        token
    }

    fn resolved(token: crate::dedup::KeyToken) -> [u8; 16] {
        crate::dedup::resolve_key(token)
    }

    #[test]
    fn dirty_coverage_and_baselines_track_windows_versions_and_range_scopes() {
        let mut coverage = KeyCoverage::new(0);
        coverage.insert(0, WINDOW, key(1));
        coverage.insert(WINDOW, WINDOW, key(2));
        assert!(coverage.covers(0, WINDOW * 2));
        assert_eq!(
            coverage
                .pieces(0, WINDOW * 2)
                .into_iter()
                .map(|span| resolved(span.key))
                .collect::<Vec<_>>(),
            vec![[1; 16], [2; 16]]
        );
        assert!(!coverage.covers(0, WINDOW * 3));
        assert!(!coverage.covers(WINDOW / 2, WINDOW * 3 / 2));
        let mut replaced = KeyCoverage::new(0);
        replaced.insert(0, WINDOW, key(1));
        replaced.insert(0, WINDOW, key(9));
        assert_eq!(resolved(replaced.pieces(0, WINDOW)[0].key), [9; 16]);
        replaced.trim(WINDOW / 2, WINDOW);
        assert!(!replaced.covers(0, WINDOW));

        let id = resource();
        insert_buffer_key(id, 0, WINDOW, key(5), 7);
        insert_buffer_key(id, 0, WINDOW, key(4), 6);
        assert_eq!(
            resolved(baseline_buffer_keys(id, 0, WINDOW)[0].key),
            [5; 16]
        );
        insert_buffer_key(id, 0, WINDOW, key(9), 8);
        insert_buffer_key(id, 0, WINDOW, key(1), 7);
        assert_eq!(
            resolved(baseline_buffer_keys(id, 0, WINDOW)[0].key),
            [9; 16]
        );
        clear_buffer_baseline(id, 7);
        assert!(baseline_buffer_covers(id, WINDOW));
        clear_buffer_baseline(id, 8);
        assert!(!baseline_buffer_covers(id, WINDOW));

        let id = resource();
        insert_memory_key(id, 0x1000, 0x1000, WINDOW, key(3), 4);
        assert!(baseline_memory_covers(id, 0x1000, WINDOW));
        assert!(!baseline_memory_covers(id, 0x2000, WINDOW));
        assert_eq!(
            resolved(baseline_memory_keys(id, 0x1000, 0x1000, 0x1000 + WINDOW)[0].key),
            [3; 16]
        );

        let id = resource();
        let layer = (1, 2, 3, 0);
        insert_image_key(id, layer, 0, WINDOW, key(1), 5);
        insert_image_key(id, layer, WINDOW, WINDOW / 2, key(2), 5);
        let spans = baseline_image_layer(id, layer).unwrap();
        assert_eq!(
            spans.iter().map(|span| span.len).sum::<u64>(),
            WINDOW * 3 / 2
        );
        clear_image_layer(id, layer, 4);
        assert!(baseline_covers_image_layer(id, layer));
        clear_image_layer(id, layer, 5);
        assert!(!baseline_covers_image_layer(id, layer));
    }
}
