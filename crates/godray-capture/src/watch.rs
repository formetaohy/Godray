use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};

use godray_core::ObjectId;

#[cfg(windows)]
#[path = "watch_windows.rs"]
mod platform;
#[cfg(not(windows))]
#[path = "watch_posix.rs"]
mod platform;

const PROTECTED: u8 = 0;
const OPEN: u8 = 1;
const SCANNING: u8 = 2;
const DIRTY: u8 = 3;
const PARTIAL: u8 = 1;
const FULL: u8 = 2;
const GAP_MERGE_TOLERANCE: u64 = 256;
const PARALLEL_PAGE_MIN: usize = 2048;

#[derive(Clone)]
pub struct Mapping {
    pub offset: u64,
    pub size: u64,
    pub real: usize,
}

impl Mapping {
    fn end(&self) -> u64 {
        self.offset.saturating_add(self.size)
    }
}

pub struct Watch {
    memory: ObjectId,
    size: u64,
    shadow: platform::Block,
    baseline: platform::LazyBlock,
    states: Vec<AtomicU8>,
    baselined: Vec<AtomicU8>,
    synced: Vec<AtomicU8>,
    open: AtomicUsize,
    scan: Mutex<()>,
    mappings: Mutex<Vec<Mapping>>,
    dirty: Mutex<Vec<usize>>,
}

impl Watch {
    fn real_spans(&self, start: u64, end: u64, mappings: &[Mapping]) -> Vec<(u64, u64, usize)> {
        let mut spans = Vec::new();
        for mapping in mappings {
            let first = start.max(mapping.offset);
            let last = end.min(mapping.end());
            if last <= first {
                continue;
            }
            let delta = usize::try_from(first - mapping.offset).unwrap_or(0);
            spans.push((first, last, mapping.real.wrapping_add(delta)));
        }
        spans
    }

    fn seed_page(&self, page: usize, mappings: &[Mapping]) {
        self.baseline.commit_page(page);
        self.seed_page_committed(page, mappings);
    }

    fn seed_page_committed(&self, page: usize, mappings: &[Mapping]) {
        let start = page as u64 * platform::page_size();
        let end = (start + platform::page_size()).min(self.size);
        let page_offset = page * platform::page_size() as usize;
        let length = usize::try_from(end - start).unwrap_or(0);
        if length == 0 {
            return;
        }
        unsafe {
            std::ptr::write_bytes(self.baseline.ops().add(page_offset), 0, length);
        }
        crate::writerproof::account_baseline(0, length as u64);
        for (first, last, real) in self.real_spans(start, end, mappings) {
            let delta = usize::try_from(first - start).unwrap_or(0);
            let span = usize::try_from(last - first).unwrap_or(0);
            if span == 0 {
                continue;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(
                    real as *const u8,
                    self.baseline.ops().add(page_offset + delta),
                    span,
                );
            }
            crate::writerproof::account_baseline(span as u64, 0);
        }
        self.baselined[page].store(FULL, Ordering::Release);
    }

    fn seed_pages(&self, pages: &[usize], mappings: &[Mapping]) {
        let page_size = platform::page_size();
        let mut index = 0;
        while index < pages.len() {
            let first = pages[index];
            let mut last = first;
            while index + 1 < pages.len() && pages[index + 1] == last + 1 {
                index += 1;
                last = pages[index];
            }
            let start = first as u64 * page_size;
            let end = ((last as u64 + 1) * page_size).min(self.size);
            let length = usize::try_from(end - start).unwrap_or(0);
            if length > 0 {
                let base = first * page_size as usize;
                unsafe {
                    std::ptr::write_bytes(self.baseline.ops().add(base), 0, length);
                }
                crate::writerproof::account_baseline(0, length as u64);
                for (span_start, span_end, real) in self.real_spans(start, end, mappings) {
                    let delta = usize::try_from(span_start - start).unwrap_or(0);
                    let span = usize::try_from(span_end - span_start).unwrap_or(0);
                    if span == 0 {
                        continue;
                    }
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            real as *const u8,
                            self.baseline.ops().add(base + delta),
                            span,
                        );
                    }
                    crate::writerproof::account_baseline(span as u64, 0);
                }
                for baselined in &self.baselined[first..=last] {
                    baselined.store(FULL, Ordering::Release);
                }
            }
            index += 1;
        }
    }

    fn seed_ranges(&self, page: usize, ranges: &[(u64, u64)], mappings: &[Mapping]) {
        self.baseline.commit_page(page);
        let page_size = platform::page_size();
        let page_start = page as u64 * page_size;
        let page_end = (page_start + page_size).min(self.size);
        let mut copied = false;
        for &(start, end) in ranges {
            let start = start.max(page_start);
            let end = end.min(page_end);
            if end <= start {
                continue;
            }
            for (first, last, real) in self.real_spans(start, end, mappings) {
                let length = usize::try_from(last - first).unwrap_or(0);
                let offset = usize::try_from(first).unwrap_or(0);
                if length == 0 {
                    continue;
                }
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        real as *const u8,
                        self.baseline.ops().add(offset),
                        length,
                    );
                }
                crate::writerproof::account_baseline(length as u64, 0);
                copied = true;
            }
        }
        if copied {
            self.baselined[page].store(PARTIAL, Ordering::Release);
        }
    }

    fn seed_baseline_from_shadow(&self, page: usize, mappings: &[Mapping]) {
        self.baseline.commit_page(page);
        let page_size = platform::page_size();
        let start = page as u64 * page_size;
        let end = (start + page_size).min(self.size);
        let page_offset = page * page_size as usize;
        let length = usize::try_from(end - start).unwrap_or(0);
        if length == 0 {
            return;
        }
        unsafe {
            std::ptr::write_bytes(self.baseline.ops().add(page_offset), 0, length);
        }
        crate::writerproof::account_baseline(0, length as u64);
        for (first, last, _) in self.real_spans(start, end, mappings) {
            let delta = usize::try_from(first - start).unwrap_or(0);
            let span = usize::try_from(last - first).unwrap_or(0);
            if span == 0 {
                continue;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(
                    self.shadow.ops().add(page_offset + delta),
                    self.baseline.ops().add(page_offset + delta),
                    span,
                );
            }
            crate::writerproof::account_baseline(span as u64, 0);
        }
        self.baselined[page].store(FULL, Ordering::Release);
    }

    fn refresh_page(&self, page: usize, mappings: &[Mapping]) {
        let start = page as u64 * platform::page_size();
        let end = (start + platform::page_size()).min(self.size);
        let page_offset = page * platform::page_size() as usize;
        let plan = crate::writerproof::plan(self.memory, start, end);
        let clean = plan.ranges.is_empty();
        if !plan.cached && clean {
            self.synced[page].store(1, Ordering::Release);
            if !self.baseline_seeded(page) {
                self.seed_baseline_from_shadow(page, mappings);
            }
            return;
        }
        for (first, last, real) in self.real_spans(start, end, mappings) {
            let delta = usize::try_from(first - start).unwrap_or(0);
            let length = usize::try_from(last - first).unwrap_or(0);
            if length == 0 {
                continue;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(
                    real as *const u8,
                    self.shadow.ops().add(page_offset + delta),
                    length,
                );
            }
        }
        self.synced[page].store(1, Ordering::Release);
        if plan.proven && clean {
            if self.baseline_seeded(page) {
                self.baseline.release_pages(&[page]);
            }
            self.baselined[page].store(0, Ordering::Release);
        } else if plan.cached && !clean {
            self.seed_ranges(page, &plan.ranges, mappings);
        } else {
            self.seed_baseline_from_shadow(page, mappings);
        }
    }

    fn baseline_seeded(&self, page: usize) -> bool {
        self.baselined[page].load(Ordering::Acquire) != 0
    }

    fn baseline_full(&self, page: usize) -> bool {
        self.baselined[page].load(Ordering::Acquire) == FULL
    }

    fn queue_dirty(&self, page: usize) {
        self.dirty
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(page);
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut registry = registry()
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let base = self.shadow.app() as usize;
        if registry
            .get(&base)
            .is_some_and(|existing| std::ptr::eq(Arc::as_ptr(existing), self))
        {
            registry.remove(&base);
            let mut index = memory_index()
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if index.get(&self.memory) == Some(&base) {
                index.remove(&self.memory);
            }
        }
    }
}

fn registry() -> &'static RwLock<BTreeMap<usize, Arc<Watch>>> {
    static REGISTRY: OnceLock<RwLock<BTreeMap<usize, Arc<Watch>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn memory_index() -> &'static RwLock<std::collections::HashMap<ObjectId, usize>> {
    static INDEX: OnceLock<RwLock<std::collections::HashMap<ObjectId, usize>>> = OnceLock::new();
    INDEX.get_or_init(|| RwLock::new(std::collections::HashMap::new()))
}

fn open_watches() -> &'static AtomicUsize {
    static OPEN: AtomicUsize = AtomicUsize::new(0);
    &OPEN
}

pub fn any_open() -> bool {
    open_watches().load(Ordering::Acquire) != 0
}

fn fault_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn lifecycle_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn fault_critical() -> MutexGuard<'static, ()> {
    fault_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lookup(address: usize) -> Option<(Arc<Watch>, usize)> {
    let registry = registry()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (_, watch) = registry.range(..=address).next_back()?;
    let base = watch.shadow.app() as usize;
    let size = usize::try_from(watch.size).unwrap_or(usize::MAX);
    if address < base || address >= base.saturating_add(size) {
        return None;
    }
    Some((Arc::clone(watch), address - base))
}

fn find(memory: ObjectId) -> Option<Arc<Watch>> {
    let base = *memory_index()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&memory)?;
    registry()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&base)
        .cloned()
}

fn faulted(address: usize) -> bool {
    let Some((watch, delta)) = lookup(address) else {
        return false;
    };
    let _critical = fault_critical();
    let page = delta / platform::page_size() as usize;
    let Some(state) = watch.states.get(page) else {
        return false;
    };
    let current = state.load(Ordering::Acquire);
    match current {
        PROTECTED => {
            let mappings = watch
                .mappings
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            watch.refresh_page(page, &mappings);
            watch.shadow.open_page(page);
            drop(mappings);
            state.store(OPEN, Ordering::Release);
            if watch.open.fetch_add(1, Ordering::AcqRel) == 0 {
                open_watches().fetch_add(1, Ordering::AcqRel);
            }
            watch.queue_dirty(page);
        }
        SCANNING => {
            state.store(DIRTY, Ordering::Release);
            watch.shadow.open_page(page);
            watch.queue_dirty(page);
        }
        DIRTY => {
            watch.shadow.open_page(page);
            watch.queue_dirty(page);
        }
        OPEN => {
            watch.shadow.open_page(page);
        }
        _ => return false,
    }
    true
}

fn install() {
    platform::install();
}

pub fn map(
    memory: ObjectId,
    allocation: u64,
    offset: u64,
    size: u64,
    real: usize,
) -> Option<usize> {
    install();
    if size == 0 || real == 0 || allocation == 0 {
        return None;
    }
    let _lifecycle = lifecycle_lock();
    let watch = match find(memory) {
        Some(watch) => watch,
        None => {
            let shadow = platform::Block::create(allocation)?;
            let baseline = platform::LazyBlock::create(allocation)?;
            let states = (0..allocation.div_ceil(platform::page_size()))
                .map(|_| AtomicU8::new(PROTECTED))
                .collect();
            let baselined = (0..allocation.div_ceil(platform::page_size()))
                .map(|_| AtomicU8::new(0))
                .collect();
            let synced = (0..allocation.div_ceil(platform::page_size()))
                .map(|_| AtomicU8::new(0))
                .collect();
            let watch = Arc::new(Watch {
                memory,
                size: allocation,
                shadow,
                baseline,
                states,
                baselined,
                synced,
                open: AtomicUsize::new(0),
                scan: Mutex::new(()),
                mappings: Mutex::new(Vec::new()),
                dirty: Mutex::new(Vec::new()),
            });
            let base = watch.shadow.app() as usize;
            let mut registry = registry()
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match registry.get(&base).cloned() {
                Some(existing) => existing,
                None => {
                    registry.insert(base, Arc::clone(&watch));
                    memory_index()
                        .write()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .insert(memory, base);
                    watch
                }
            }
        }
    };
    watch
        .mappings
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(Mapping { offset, size, real });
    let page_size = platform::page_size();
    let first_page = offset / page_size;
    let last_page = (offset.saturating_add(size).saturating_sub(1) / page_size)
        .min(watch.states.len().saturating_sub(1) as u64);
    for page in first_page..=last_page {
        if let Some(baselined) = watch.baselined.get(page as usize) {
            baselined.store(0, Ordering::Release);
        }
        if let Some(synced) = watch.synced.get(page as usize) {
            synced.store(0, Ordering::Release);
        }
    }
    let base = watch.shadow.app() as usize;
    Some(base.wrapping_add(usize::try_from(offset).ok()?))
}

pub struct Sweep {
    writes: Vec<(ObjectId, u64, Vec<u8>)>,
    pub uncovered: Vec<(ObjectId, u64, u64)>,
}

impl Sweep {
    pub fn writes(&self) -> &[(ObjectId, u64, Vec<u8>)] {
        &self.writes
    }

    pub fn is_empty(&self) -> bool {
        self.writes.is_empty()
    }

    pub fn empty() -> Self {
        Self {
            writes: Vec::new(),
            uncovered: Vec::new(),
        }
    }

    pub fn from_writes(writes: Vec<(ObjectId, u64, Vec<u8>)>) -> Self {
        Self {
            writes,
            uncovered: Vec::new(),
        }
    }

    pub fn merge(&mut self, mut other: Self) {
        self.writes.append(&mut other.writes);
        self.uncovered.append(&mut other.uncovered);
    }
}

pub(crate) fn seed_pages_locked(memory: ObjectId, start: u64, end: u64) {
    if end <= start {
        return;
    }
    let Some(watch) = find(memory) else {
        return;
    };
    let mappings = watch
        .mappings
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let page_size = platform::page_size();
    let first_page = usize::try_from(start / page_size).unwrap_or(0);
    let last_page = usize::try_from(end.saturating_sub(1) / page_size).unwrap_or(usize::MAX);
    for page in first_page..=last_page.min(watch.states.len().saturating_sub(1)) {
        if watch.baseline_full(page) {
            continue;
        }
        watch.seed_page(page, &mappings);
    }
}

pub(crate) fn seed_write_ranges_locked(memory: ObjectId, start: u64, end: u64) {
    if end <= start {
        return;
    }
    let Some(watch) = find(memory) else {
        return;
    };
    if !crate::writerproof::cached(memory) {
        seed_pages_locked(memory, start, end);
        return;
    }
    let mappings = watch
        .mappings
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let page_size = platform::page_size();
    let first_page = usize::try_from(start / page_size).unwrap_or(0);
    let last_page = usize::try_from(end.saturating_sub(1) / page_size).unwrap_or(usize::MAX);
    for page in first_page..=last_page.min(watch.states.len().saturating_sub(1)) {
        let page_start = page as u64 * page_size;
        let page_end = (page_start + page_size).min(watch.size);
        let clip_start = start.max(page_start);
        let clip_end = end.min(page_end);
        if clip_end <= clip_start {
            continue;
        }
        match watch.states[page].load(Ordering::Acquire) {
            OPEN => watch.seed_ranges(page, &[(clip_start, clip_end)], &mappings),
            SCANNING | DIRTY => {
                watch.baselined[page].store(0, Ordering::Release);
            }
            _ => {}
        }
    }
}

pub fn with_shadow<R>(
    memory: ObjectId,
    offset: u64,
    len: u64,
    read: impl FnOnce(Option<&[u8]>) -> R,
) -> R {
    let Some(watch) = find(memory) else {
        return read(None);
    };
    if len == 0 {
        return read(Some(&[]));
    }
    if offset.saturating_add(len) > watch.size {
        return read(None);
    }
    let Ok(start) = usize::try_from(offset) else {
        return read(None);
    };
    let Ok(length) = usize::try_from(len) else {
        return read(None);
    };
    let base = watch.shadow.ops();
    let slice = unsafe { std::slice::from_raw_parts(base.add(start), length) };
    read(Some(slice))
}

pub fn read_shadow(memory: ObjectId, offset: u64, len: u64) -> Option<Vec<u8>> {
    with_shadow(memory, offset, len, |bytes| bytes.map(<[u8]>::to_vec))
}

pub fn scan() -> Sweep {
    if !any_open() {
        return Sweep::empty();
    }
    let started = std::time::Instant::now();
    let watches: Vec<Arc<Watch>> = {
        let registry = registry()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry.values().cloned().collect()
    };
    let mut sweep = Sweep::empty();
    for watch in watches {
        scan_watch(&watch, &mut sweep);
    }
    crate::writerproof::account_scan_nanos(started.elapsed());
    sweep
}

pub fn finish(memory: ObjectId) -> Sweep {
    let _lifecycle = lifecycle_lock();
    let Some(watch) = find(memory) else {
        return Sweep::empty();
    };
    let started = std::time::Instant::now();
    let mut sweep = Sweep::empty();
    scan_watch(&watch, &mut sweep);
    crate::writerproof::account_scan_nanos(started.elapsed());
    watch
        .mappings
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    let base = watch.shadow.app() as usize;
    let mut registry = registry()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if registry
        .get(&base)
        .is_some_and(|existing| Arc::ptr_eq(existing, &watch))
    {
        registry.remove(&base);
        let mut index = memory_index()
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if index.get(&memory) == Some(&base) {
            index.remove(&memory);
        }
    }
    sweep
}

fn collect_diff(
    shadow: &[u8],
    baseline: &[u8],
    base: u64,
    tolerance: usize,
    segments: &mut Vec<(u64, usize, usize)>,
) {
    let length = shadow.len().min(baseline.len());
    let mut index = 0usize;
    while index < length {
        let mismatch = if index + 8 <= length {
            let left = u64::from_le_bytes(shadow[index..index + 8].try_into().expect("lane"));
            let right = u64::from_le_bytes(baseline[index..index + 8].try_into().expect("lane"));
            let xor = left ^ right;
            if xor == 0 {
                index += 8;
                continue;
            }
            (xor.trailing_zeros() / 8) as usize
        } else if shadow[index] != baseline[index] {
            0
        } else {
            index += 1;
            continue;
        };
        let first = index + mismatch;
        let mut last_diff = first;
        index = first + 1;
        while index < length {
            if shadow[index] != baseline[index] {
                last_diff = index;
            } else if index - last_diff > tolerance {
                break;
            }
            index += 1;
        }
        segments.push((base + first as u64, first, last_diff + 1));
        index = last_diff + 1;
    }
}

type ClaimedPage = (usize, Vec<(u64, u64)>, Vec<u8>, bool, bool);

struct PageScan {
    page: usize,
    segments: Vec<(u64, Vec<u8>)>,
    keep_baseline: bool,
}

fn snapshot_range(claimed: &[ClaimedPage], start: u64, length: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(length);
    let mut position = start;
    let end = start.checked_add(length as u64)?;
    while position < end {
        let page = usize::try_from(position / platform::page_size()).ok()?;
        let index = claimed
            .binary_search_by_key(&page, |(candidate, ..)| *candidate)
            .ok()?;
        let (_, _, snapshot, _, _) = &claimed[index];
        let page_start = page as u64 * platform::page_size();
        let offset = usize::try_from(position - page_start).ok()?;
        let available = snapshot.len().saturating_sub(offset);
        if available == 0 {
            return None;
        }
        let take = usize::try_from(end - position).ok()?.min(available);
        bytes.extend_from_slice(&snapshot[offset..offset + take]);
        position = position.saturating_add(take as u64);
    }
    Some(bytes)
}

fn scan_page(
    watch: &Watch,
    mappings: &[Mapping],
    page: usize,
    slow: &[(u64, u64)],
    snapshot: &[u8],
    full: bool,
    keep_baseline: bool,
) -> Option<PageScan> {
    let start = page as u64 * platform::page_size();
    let end = (start + platform::page_size()).min(watch.size);
    let length = usize::try_from(end - start).unwrap_or(0);
    if length == 0 {
        return None;
    }
    if full {
        crate::writerproof::account_page(false, length as u64);
        let mut pieces: Vec<(u64, Vec<u8>)> = Vec::new();
        for (first, last, _) in watch.real_spans(start, end, mappings) {
            if last <= first {
                continue;
            }
            let lower = usize::try_from(first - start).unwrap_or(0);
            let upper = usize::try_from(last - start).unwrap_or(0);
            pieces.push((first, snapshot[lower..upper].to_vec()));
        }
        return Some(PageScan {
            page,
            segments: pieces,
            keep_baseline,
        });
    }
    crate::writerproof::account_page(slow.is_empty(), length as u64);
    let baseline = if slow.is_empty() {
        None
    } else {
        Some(unsafe {
            std::slice::from_raw_parts(
                watch
                    .baseline
                    .ops()
                    .add(page * platform::page_size() as usize),
                length,
            )
        })
    };
    let mut pieces: Vec<(u64, Vec<u8>)> = Vec::new();
    for (first, last, real) in watch.real_spans(start, end, mappings) {
        if last <= first {
            continue;
        }
        let lower = usize::try_from(first - start).unwrap_or(0);
        let upper = usize::try_from(last - start).unwrap_or(0);
        let slice = &snapshot[lower..upper];
        let reference = unsafe { std::slice::from_raw_parts(real as *const u8, upper - lower) };
        let mut cursor = first;
        let mut index = slow.partition_point(|(_, range_end)| *range_end <= first);
        while index < slow.len() && slow[index].0 < last {
            let (range_start, range_end) = slow[index];
            let fast_end = range_start.max(cursor).min(last);
            if cursor < fast_end {
                collect_fast(slice, reference, first, cursor, fast_end, &mut pieces);
            }
            let slow_first = range_start.max(cursor);
            let slow_last = range_end.min(last);
            if slow_first < slow_last {
                let baseline = baseline.expect("slow watch page carries a baseline");
                let baseline_first = usize::try_from(slow_first - start).unwrap_or(0);
                let baseline_last = usize::try_from(slow_last - start).unwrap_or(0);
                let shadow = &snapshot[baseline_first..baseline_last];
                let reference = &baseline[baseline_first..baseline_last];
                let mut spans = Vec::new();
                collect_diff(
                    shadow,
                    reference,
                    slow_first,
                    GAP_MERGE_TOLERANCE as usize,
                    &mut spans,
                );
                for (base, first, last) in spans {
                    pieces.push((base, shadow[first..last].to_vec()));
                }
            }
            cursor = cursor.max(slow_last);
            index += 1;
        }
        if cursor < last {
            collect_fast(slice, reference, first, cursor, last, &mut pieces);
        }
    }
    pieces.sort_unstable_by_key(|(base, _)| *base);
    pieces.dedup();
    Some(PageScan {
        page,
        segments: pieces,
        keep_baseline,
    })
}

fn collect_fast(
    slice: &[u8],
    reference: &[u8],
    first: u64,
    from: u64,
    to: u64,
    pieces: &mut Vec<(u64, Vec<u8>)>,
) {
    let lower = usize::try_from(from - first).unwrap_or(0);
    let upper = usize::try_from(to - first).unwrap_or(0);
    let shadow = &slice[lower..upper];
    let reference = &reference[lower..upper];
    let mut spans = Vec::new();
    collect_diff(shadow, reference, from, 64, &mut spans);
    for (base, start, end) in spans {
        pieces.push((base, shadow[start..end].to_vec()));
    }
}

fn store_baseline(watch: &Watch, start: u64, bytes: &[u8]) {
    let page_size = platform::page_size();
    let end = start.saturating_add(bytes.len() as u64);
    let mut page = start / page_size;
    while page * page_size < end {
        if watch.baseline_seeded(page as usize) {
            let page_start = page * page_size;
            let copy_start = start.max(page_start);
            let copy_end = end.min(page_start + page_size);
            let lower = usize::try_from(copy_start - start).unwrap_or(0);
            let length = usize::try_from(copy_end - copy_start).unwrap_or(0);
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr().add(lower),
                    watch
                        .baseline
                        .ops()
                        .add(usize::try_from(copy_start).unwrap_or(0)),
                    length,
                );
            }
        }
        page += 1;
    }
}

fn scan_watch(watch: &Arc<Watch>, sweep: &mut Sweep) {
    let _serial = watch
        .scan
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if watch.open.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut candidates: Vec<usize> = std::mem::take(
        &mut *watch
            .dirty
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    );
    candidates.sort_unstable();
    candidates.dedup();
    let mut claimed: Vec<ClaimedPage>;
    let mappings: Vec<Mapping>;
    {
        let _critical = fault_critical();
        mappings = watch
            .mappings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let seal: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|page| matches!(watch.states[*page].load(Ordering::Acquire), OPEN | DIRTY))
            .collect();
        watch.shadow.seal_pages(&seal);
        let mut pages = Vec::new();
        for page in &seal {
            let page = *page;
            if watch.states[page]
                .compare_exchange(OPEN, SCANNING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
                || watch.states[page]
                    .compare_exchange(DIRTY, SCANNING, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                pages.push(page);
            }
        }
        if pages.is_empty() {
            watch.shadow.open_pages(&seal);
            return;
        }
        crate::writerproof::account_scan();
        let mut claimed_pages = Vec::with_capacity(pages.len());
        let mut seed_pages = Vec::new();
        let mut unstable = Vec::new();
        for page in pages {
            let start = page as u64 * platform::page_size();
            let end = (start + platform::page_size()).min(watch.size);
            let length = usize::try_from(end - start).unwrap_or(0);
            if length == 0 {
                continue;
            }
            let page_size = platform::page_size() as usize;
            let offset = page * page_size;
            let first = unsafe {
                std::slice::from_raw_parts(watch.shadow.ops().add(offset), length).to_vec()
            };
            let current =
                unsafe { std::slice::from_raw_parts(watch.shadow.ops().add(offset), length) };
            if first.as_slice() != current {
                watch.states[page].store(DIRTY, Ordering::Release);
                unstable.push(page);
                continue;
            }
            let plan = crate::writerproof::plan(watch.memory, start, end);
            let full = !plan.cached && watch.synced[page].load(Ordering::Acquire) == 0;
            let keep_baseline = !plan.cached;
            let slow = if full {
                Vec::new()
            } else {
                let slow = if !plan.cached || (plan.ranges.is_empty() && !plan.proven) {
                    vec![(start, end)]
                } else {
                    plan.ranges
                };
                if !slow.is_empty()
                    && !watch.baseline_seeded(page)
                    && !(slow.len() == 1 && slow[0] == (start, end))
                {
                    watch.seed_ranges(page, &slow, &mappings);
                }
                slow
            };
            if !full && !slow.is_empty() && !watch.baseline_seeded(page) {
                seed_pages.push(page);
            }
            claimed_pages.push((page, slow, first, full, keep_baseline));
        }
        watch.baseline.commit_pages(&seed_pages);
        watch.seed_pages(&seed_pages, &mappings);
        watch.shadow.open_pages(&unstable);
        for page in unstable {
            watch.queue_dirty(page);
        }
        claimed = claimed_pages;
    }
    claimed.sort_unstable_by_key(|(page, ..)| *page);
    let mut scans: Vec<PageScan> = if claimed.len() >= PARALLEL_PAGE_MIN {
        let workers = std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .min(claimed.len());
        let chunk = claimed.len().div_ceil(workers);
        let watch = &**watch;
        let mappings = mappings.as_slice();
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for chunk in claimed.chunks(chunk) {
                handles.push(scope.spawn(move || {
                    chunk
                        .iter()
                        .filter_map(|(page, slow, snapshot, full, keep)| {
                            scan_page(watch, mappings, *page, slow, snapshot, *full, *keep)
                        })
                        .collect::<Vec<PageScan>>()
                }));
            }
            handles
                .into_iter()
                .flat_map(|handle| {
                    handle
                        .join()
                        .expect("godray watch page scan worker must not panic")
                })
                .collect()
        })
    } else {
        claimed
            .iter()
            .filter_map(|(page, slow, snapshot, full, keep)| {
                scan_page(watch, &mappings, *page, slow, snapshot, *full, *keep)
            })
            .collect()
    };
    scans.sort_unstable_by_key(|scan| scan.page);
    let mut segments: Vec<(u64, Vec<u8>)> = Vec::new();
    for scan in &scans {
        for (base, bytes) in &scan.segments {
            segments.push((*base, bytes.clone()));
        }
    }
    segments.sort_unstable_by_key(|(start, _)| *start);
    let mut runs: Vec<(u64, Vec<u8>)> = Vec::with_capacity(segments.len());
    for (start, bytes) in segments {
        match runs.last_mut() {
            Some((tail_start, tail_bytes)) => {
                let tail_end = tail_start.saturating_add(tail_bytes.len() as u64);
                if tail_end >= start {
                    let overlap =
                        usize::try_from((tail_end - start).min(bytes.len() as u64)).unwrap_or(0);
                    tail_bytes.extend_from_slice(&bytes[overlap..]);
                    continue;
                }
                let gap = start - tail_end;
                if gap <= GAP_MERGE_TOLERANCE
                    && let Some(fill) =
                        snapshot_range(&claimed, tail_end, usize::try_from(gap).unwrap_or(0))
                {
                    tail_bytes.extend_from_slice(&fill);
                    tail_bytes.extend_from_slice(&bytes);
                    continue;
                }
                runs.push((start, bytes));
            }
            _ => runs.push((start, bytes)),
        }
    }
    let segments = runs;
    if !segments.is_empty() {
        let started = std::time::Instant::now();
        let mut waited = false;
        for control in crate::state::reads_referencing_memory(watch.memory) {
            control.wait_signaled();
            waited = true;
        }
        if waited {
            crate::state::account_gate(started.elapsed());
        }
    }
    let mut written: Vec<(u64, u64)> = Vec::new();
    for (start, bytes) in &segments {
        let end = start.saturating_add(bytes.len() as u64);
        for (first, last, real) in watch.real_spans(*start, end, &mappings) {
            let lower = usize::try_from(first - start).unwrap_or(0);
            let upper = usize::try_from(last - start).unwrap_or(0);
            if upper <= lower || upper > bytes.len() {
                continue;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes[lower..upper].as_ptr(),
                    real as *mut u8,
                    upper - lower,
                );
            }
            written.push((first, last));
        }
        let covered = watch
            .real_spans(*start, end, &mappings)
            .iter()
            .fold(0u64, |total, (first, last, _)| total + (last - first));
        if covered < end - start {
            sweep.uncovered.push((watch.memory, *start, end));
        }
        store_baseline(watch, *start, bytes);
    }
    {
        let _critical = fault_critical();
        let mut release = Vec::new();
        let mut reopen = Vec::new();
        for scan in &scans {
            let page = scan.page;
            let state = &watch.states[page];
            match state.load(Ordering::Acquire) {
                SCANNING => {
                    state.store(PROTECTED, Ordering::Release);
                    if watch.open.fetch_sub(1, Ordering::AcqRel) == 1 {
                        open_watches().fetch_sub(1, Ordering::AcqRel);
                    }
                    watch.synced[page].store(1, Ordering::Release);
                    if watch.baseline_seeded(page) && !scan.keep_baseline {
                        release.push(page);
                    }
                }
                DIRTY => {
                    state.store(OPEN, Ordering::Release);
                    reopen.push(page);
                }
                _ => {}
            }
        }
        watch.shadow.open_pages(&reopen);
        for page in reopen {
            watch.queue_dirty(page);
        }
        watch.baseline.release_pages(&release);
        for page in release {
            watch.baselined[page].store(0, Ordering::Release);
        }
    }
    if !written.is_empty()
        && let Some(domain) = crate::coherence::memory_domain(watch.memory)
    {
        let windows: Vec<(u64, u64)> = mappings
            .iter()
            .map(|mapping| (mapping.offset, mapping.end()))
            .collect();
        domain.flush(written, &windows);
    }
    for (start, bytes) in segments {
        sweep.writes.push((watch.memory, start, bytes));
    }
}

fn runs(pages: &[usize], size: u64, base: *mut u8, page_size: u64) -> Vec<(*mut u8, usize)> {
    let mut spans = Vec::new();
    let mut index = 0;
    while index < pages.len() {
        let first = pages[index];
        let mut last = first;
        while index + 1 < pages.len() && pages[index + 1] == last + 1 {
            index += 1;
            last = pages[index];
        }
        let start = first as u64 * page_size;
        let end = ((last as u64 + 1) * page_size).min(size);
        spans.push((
            unsafe { base.add(start as usize) },
            usize::try_from(end - start).unwrap_or(0),
        ));
        index += 1;
    }
    spans
}
