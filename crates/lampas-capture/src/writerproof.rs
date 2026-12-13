use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

use lampas_core::ObjectId;

pub struct MemoryPlan {
    pub cached: bool,
    pub proven: bool,
    pub ranges: Vec<(u64, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlapWriter {
    Host,
    Device,
    Unordered,
}

#[derive(Default)]
struct MemoryWrites {
    map: crate::dirty::IntervalMap,
    fresh: crate::dirty::IntervalMap,
    fresh_queues: BTreeMap<Option<usize>, crate::dirty::IntervalMap>,
    recent_queues: BTreeMap<Option<usize>, crate::dirty::IntervalMap>,
}

impl MemoryWrites {
    fn insert(&mut self, queue: Option<usize>, start: u64, end: u64) {
        self.map.insert(start, end);
        self.fresh.insert(start, end);
        self.fresh_queues
            .entry(queue)
            .or_default()
            .insert(start, end);
    }

    fn intersects(&self, start: u64, end: u64) -> bool {
        self.map.intersects(start, end)
    }

    fn writer(&self, start: u64, end: u64) -> OverlapWriter {
        if !self
            .fresh_queues
            .values()
            .any(|map| map.intersects(start, end))
        {
            return OverlapWriter::Host;
        }
        let mut queues = std::collections::BTreeSet::new();
        for (queue, map) in self.fresh_queues.iter().chain(self.recent_queues.iter()) {
            if map.intersects(start, end) {
                queues.insert(*queue);
            }
        }
        match queues.len() {
            0 | 1 => OverlapWriter::Device,
            _ => OverlapWriter::Unordered,
        }
    }

    fn settle(&mut self) {
        self.fresh.clear();
        self.recent_queues = std::mem::take(&mut self.fresh_queues);
    }

    fn finish_frame(&mut self) {
        self.fresh.clear();
        self.fresh_queues.clear();
        self.recent_queues.clear();
    }
}

#[derive(Clone, Copy, Default)]
struct MemoryClass {
    cached: Option<bool>,
    queried: bool,
}

#[derive(Default)]
struct MemoryEntry {
    writes: MemoryWrites,
    poisoned: bool,
    class: MemoryClass,
}

#[derive(Default)]
struct Journal {
    memories: BTreeMap<ObjectId, MemoryEntry>,
    suspects: BTreeSet<ObjectId>,
    shader_writes_seen: bool,
    generation: u64,
}

impl Journal {
    fn entry(&mut self, memory: ObjectId) -> &mut MemoryEntry {
        self.memories.entry(memory).or_default()
    }

    fn class_is_cached(&mut self, memory: ObjectId) -> bool {
        if let Some(known) = self
            .memories
            .get(&memory)
            .and_then(|entry| entry.class.queried.then_some(entry.class.cached))
        {
            return known.unwrap_or(false);
        }
        let cached = crate::state::memory_cached(memory);
        let entry = self.entry(memory);
        entry.class.cached = cached;
        entry.class.queried = true;
        cached.unwrap_or(false)
    }
}

fn journal() -> &'static RwLock<Journal> {
    static JOURNAL: OnceLock<RwLock<Journal>> = OnceLock::new();
    JOURNAL.get_or_init(|| RwLock::new(Journal::default()))
}

fn journal_write() -> std::sync::RwLockWriteGuard<'static, Journal> {
    journal()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
pub fn note_write(memory: ObjectId, start: u64, end: u64) {
    note_write_on(None, memory, start, end);
}

pub fn note_write_on(queue: Option<usize>, memory: ObjectId, start: u64, end: u64) {
    if memory.is_none() || end <= start {
        return;
    }
    let _critical = crate::watch::fault_critical();
    {
        let mut journal = journal_write();
        journal.generation = journal.generation.wrapping_add(1);
        journal.entry(memory).writes.insert(queue, start, end);
    }
    crate::watch::seed_write_ranges_locked(memory, start, end);
}

pub fn poison(memory: ObjectId) {
    if memory.is_none() {
        return;
    }
    let _critical = crate::watch::fault_critical();
    {
        let mut journal = journal_write();
        journal.generation = journal.generation.wrapping_add(1);
        journal.entry(memory).poisoned = true;
    }
    crate::watch::seed_pages_locked(memory, 0, u64::MAX);
}

pub fn generation() -> u64 {
    journal_write().generation
}

pub fn settle_fresh(generation: u64) {
    let mut journal = journal_write();
    if journal.generation != generation {
        return;
    }
    for entry in journal.memories.values_mut() {
        entry.writes.settle();
    }
}

pub fn finish_frame() {
    let mut journal = journal_write();
    for entry in journal.memories.values_mut() {
        entry.writes.finish_frame();
    }
}

pub fn note_bda_binding(memory: ObjectId) {
    if memory.is_none() {
        return;
    }
    let _critical = crate::watch::fault_critical();
    let poisoned = {
        let mut journal = journal_write();
        if journal.shader_writes_seen {
            journal.generation = journal.generation.wrapping_add(1);
            journal.entry(memory).poisoned = true;
            true
        } else {
            journal.suspects.insert(memory);
            false
        }
    };
    if poisoned {
        crate::watch::seed_pages_locked(memory, 0, u64::MAX);
    }
}

pub fn note_shader_writes() {
    let _critical = crate::watch::fault_critical();
    let suspects = {
        let mut journal = journal_write();
        if journal.shader_writes_seen {
            return;
        }
        journal.shader_writes_seen = true;
        let suspects = std::mem::take(&mut journal.suspects);
        if !suspects.is_empty() {
            journal.generation = journal.generation.wrapping_add(1);
        }
        for memory in &suspects {
            journal.entry(*memory).poisoned = true;
        }
        suspects
    };
    for memory in suspects {
        crate::watch::seed_pages_locked(memory, 0, u64::MAX);
    }
}

fn disabled() -> bool {
    static DISABLED: OnceLock<bool> = OnceLock::new();
    *DISABLED.get_or_init(|| std::env::var_os("LAMPAS_WRITER_DISABLE").is_some())
}

pub fn poisoned(memory: ObjectId) -> bool {
    journal_write()
        .memories
        .get(&memory)
        .is_some_and(|entry| entry.poisoned)
}

pub fn fresh_writer(memory: ObjectId, start: u64, end: u64) -> OverlapWriter {
    let journal = journal_write();
    let Some(entry) = journal.memories.get(&memory) else {
        return OverlapWriter::Host;
    };
    if entry.poisoned {
        return OverlapWriter::Unordered;
    }
    entry.writes.writer(start, end)
}

#[cfg(test)]
pub fn device_write_overlaps(
    memory: ObjectId,
    start: u64,
    end: u64,
) -> Vec<(u64, u64, OverlapWriter)> {
    let mut journal = journal_write();
    let Some(entry) = journal.memories.get_mut(&memory) else {
        return Vec::new();
    };
    if entry.poisoned {
        return vec![(start, end, OverlapWriter::Unordered)];
    }
    entry
        .writes
        .map
        .clipped(start, end.saturating_sub(start))
        .into_iter()
        .map(|(offset, size)| {
            let last = offset.saturating_add(size);
            (offset, last, entry.writes.writer(offset, last))
        })
        .collect()
}

pub fn cached(memory: ObjectId) -> bool {
    journal_write().class_is_cached(memory)
}

pub fn plan(memory: ObjectId, start: u64, end: u64) -> MemoryPlan {
    let mut journal = journal_write();
    let cached = journal.class_is_cached(memory);
    let Some(entry) = journal.memories.get_mut(&memory) else {
        return MemoryPlan {
            cached,
            proven: cached && !disabled(),
            ranges: Vec::new(),
        };
    };
    let poisoned = entry.poisoned;
    let intersects = entry.writes.intersects(start, end);
    let ranges = if poisoned {
        vec![(start, end)]
    } else {
        entry
            .writes
            .map
            .clipped(start, end.saturating_sub(start))
            .into_iter()
            .map(|(offset, size)| (offset, offset.saturating_add(size)))
            .collect()
    };
    MemoryPlan {
        cached,
        proven: !disabled() && cached && !poisoned && !intersects,
        ranges,
    }
}

pub fn forget(memory: ObjectId) {
    let mut journal = journal_write();
    journal.memories.remove(&memory);
    journal.suspects.remove(&memory);
}

pub fn reset() {
    *journal_write() = Journal::default();
    stats_reset();
}

#[derive(Default)]
pub struct ScanStats {
    pub fast_pages: AtomicU64,
    pub slow_pages: AtomicU64,
    pub fast_bytes: AtomicU64,
    pub slow_bytes: AtomicU64,
    pub baseline_copy: AtomicU64,
    pub baseline_zero: AtomicU64,
    pub scans: AtomicU64,
    pub nanos: AtomicU64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ScanTotals {
    pub fast_pages: u64,
    pub slow_pages: u64,
    pub fast_bytes: u64,
    pub slow_bytes: u64,
    pub scans: u64,
    pub nanos: u64,
}

fn stats() -> &'static ScanStats {
    static STATS: OnceLock<ScanStats> = OnceLock::new();
    STATS.get_or_init(ScanStats::default)
}

fn stats_reset() {
    let stats = stats();
    stats.fast_pages.store(0, Ordering::Relaxed);
    stats.slow_pages.store(0, Ordering::Relaxed);
    stats.fast_bytes.store(0, Ordering::Relaxed);
    stats.slow_bytes.store(0, Ordering::Relaxed);
    stats.baseline_copy.store(0, Ordering::Relaxed);
    stats.baseline_zero.store(0, Ordering::Relaxed);
    stats.scans.store(0, Ordering::Relaxed);
    stats.nanos.store(0, Ordering::Relaxed);
}

pub fn account_page(fast: bool, bytes: u64) {
    let stats = stats();
    if fast {
        stats.fast_pages.fetch_add(1, Ordering::Relaxed);
        stats.fast_bytes.fetch_add(bytes, Ordering::Relaxed);
    } else {
        stats.slow_pages.fetch_add(1, Ordering::Relaxed);
        stats.slow_bytes.fetch_add(bytes, Ordering::Relaxed);
    }
}

pub fn account_scan() {
    stats().scans.fetch_add(1, Ordering::Relaxed);
}

pub fn account_scan_nanos(elapsed: std::time::Duration) {
    stats().nanos.fetch_add(
        elapsed.as_nanos().min(u128::from(u64::MAX)) as u64,
        Ordering::Relaxed,
    );
}

pub fn account_baseline(copy: u64, zero: u64) {
    let stats = stats();
    stats.baseline_copy.fetch_add(copy, Ordering::Relaxed);
    stats.baseline_zero.fetch_add(zero, Ordering::Relaxed);
}

pub fn totals() -> ScanTotals {
    let stats = stats();
    ScanTotals {
        fast_pages: stats.fast_pages.load(Ordering::Relaxed),
        slow_pages: stats.slow_pages.load(Ordering::Relaxed),
        fast_bytes: stats.fast_bytes.load(Ordering::Relaxed),
        slow_bytes: stats.slow_bytes.load(Ordering::Relaxed),
        scans: stats.scans.load(Ordering::Relaxed),
        nanos: stats.nanos.load(Ordering::Relaxed),
    }
}

pub fn report() -> String {
    let stats = stats();
    let scans = stats.scans.load(Ordering::Relaxed);
    let fast_pages = stats.fast_pages.load(Ordering::Relaxed);
    let slow_pages = stats.slow_pages.load(Ordering::Relaxed);
    let fast_bytes = stats.fast_bytes.load(Ordering::Relaxed);
    let slow_bytes = stats.slow_bytes.load(Ordering::Relaxed);
    let baseline_copy = stats.baseline_copy.load(Ordering::Relaxed);
    let baseline_zero = stats.baseline_zero.load(Ordering::Relaxed);
    let nanos = stats.nanos.load(Ordering::Relaxed);
    let total = fast_pages + slow_pages;
    let rate = if total == 0 {
        0.0
    } else {
        fast_pages as f64 * 100.0 / total as f64
    };
    format!(
        "writer proof: {scans} scans, {fast_pages} fast pages ({rate:.1}%) vs {slow_pages} slow pages, fast bytes {fast_bytes}, slow bytes {slow_bytes}, baseline copy {baseline_copy}, baseline zero {baseline_zero}, scan nanos {nanos}"
    )
}

pub fn memory_summary(memory: ObjectId) -> String {
    let mut journal = journal_write();
    let Some(entry) = journal.memories.get_mut(&memory) else {
        return format!("memory #{}: no recorded device writes", memory.raw());
    };
    let ranges = entry.writes.map.ranges();
    let covered: u64 = ranges.iter().map(|(lo, hi)| hi - lo).sum();
    format!(
        "memory #{}: {} written bytes across {} ranges{}{}",
        memory.raw(),
        if entry.writes.map.is_whole() {
            "whole".to_owned()
        } else {
            covered.to_string()
        },
        ranges.len(),
        if entry.poisoned { ", poisoned" } else { "" },
        match entry.class.cached {
            Some(true) => ", host cached",
            Some(false) => ", host uncached",
            None => "",
        },
    )
}

pub fn memories() -> Vec<ObjectId> {
    journal_write().memories.keys().copied().collect()
}

pub fn poisoned_memories() -> Vec<ObjectId> {
    journal_write()
        .memories
        .iter()
        .filter_map(|(&memory, entry)| entry.poisoned.then_some(memory))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_reports_written_ranges_and_poisoning() {
        let memory = ObjectId::from_raw(0x7f00_2001);
        note_write(memory, 16, 32);
        let report = plan(memory, 0, 4096);
        assert_eq!(report.ranges, vec![(16, 32)]);
        assert!(!report.proven);
        poison(memory);
        let report = plan(memory, 0, 4096);
        assert_eq!(report.ranges, vec![(0, 4096)]);
        assert!(!report.proven);
        forget(memory);
    }

    #[test]
    fn fresh_ranges_settle_only_for_their_scan_generation() {
        let memory = ObjectId::from_raw(0x7f00_2002);
        let captured = generation();
        note_write(memory, 0, 16);
        assert_eq!(
            device_write_overlaps(memory, 0, 16)[0].2,
            OverlapWriter::Device
        );
        settle_fresh(captured);
        assert_eq!(
            device_write_overlaps(memory, 0, 16)[0].2,
            OverlapWriter::Device
        );
        let current = generation();
        settle_fresh(current);
        assert_eq!(
            device_write_overlaps(memory, 0, 16)[0].2,
            OverlapWriter::Host
        );
        forget(memory);
    }

    #[test]
    fn multiple_fresh_queues_mark_writer_unordered() {
        let memory = ObjectId::from_raw(0x7f00_2003);
        note_write_on(Some(1), memory, 0, 16);
        assert_eq!(
            device_write_overlaps(memory, 0, 16)[0].2,
            OverlapWriter::Device
        );
        note_write_on(Some(2), memory, 0, 16);
        assert_eq!(
            device_write_overlaps(memory, 0, 16)[0].2,
            OverlapWriter::Unordered
        );
        let current = generation();
        settle_fresh(current);
        assert_eq!(
            device_write_overlaps(memory, 0, 16)[0].2,
            OverlapWriter::Host
        );
        forget(memory);
    }

    #[test]
    fn writer_sees_cross_scan_queue_history() {
        let memory = ObjectId::from_raw(0x7f00_2004);
        note_write_on(Some(1), memory, 0, 16);
        let first = generation();
        settle_fresh(first);
        note_write_on(Some(2), memory, 0, 16);
        assert_eq!(
            device_write_overlaps(memory, 0, 16)[0].2,
            OverlapWriter::Unordered
        );
        let second = generation();
        settle_fresh(second);
        assert_eq!(
            device_write_overlaps(memory, 0, 16)[0].2,
            OverlapWriter::Host
        );
        forget(memory);
    }

    #[test]
    fn finish_frame_clears_cross_frame_queue_history() {
        let memory = ObjectId::from_raw(0x7f00_2005);
        note_write_on(Some(1), memory, 0, 16);
        finish_frame();
        note_write_on(Some(2), memory, 0, 16);
        assert_eq!(
            device_write_overlaps(memory, 0, 16)[0].2,
            OverlapWriter::Device
        );
        finish_frame();
        assert_eq!(
            device_write_overlaps(memory, 0, 16)[0].2,
            OverlapWriter::Host
        );
        forget(memory);
    }

    #[test]
    fn totals_track_accounted_pages_and_time() {
        let before = totals();
        account_page(true, 4096);
        account_page(false, 8192);
        account_scan();
        account_scan_nanos(std::time::Duration::from_nanos(7));
        account_baseline(16, 32);
        let after = totals();
        assert!(after.fast_pages > before.fast_pages);
        assert!(after.slow_pages > before.slow_pages);
        assert!(after.fast_bytes > before.fast_bytes);
        assert!(after.slow_bytes > before.slow_bytes);
        assert!(after.scans > before.scans);
        assert!(after.nanos > before.nanos);
    }
}
