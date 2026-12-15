use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};

use lampas_core::ObjectId;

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

    fn refresh_page(&self, page: usize, mappings: &[Mapping]) {
        let start = page as u64 * platform::page_size();
        let end = (start + platform::page_size()).min(self.size);
        let page_offset = page * platform::page_size() as usize;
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
        let plan = crate::writerproof::plan(self.memory, start, end);
        if plan.proven && plan.ranges.is_empty() {
            if self.baseline_seeded(page) {
                self.baseline.release_pages(&[page]);
            }
            self.baselined[page].store(0, Ordering::Release);
        } else if plan.cached && !plan.ranges.is_empty() {
            self.seed_ranges(page, &plan.ranges, mappings);
        } else {
            self.seed_page(page, mappings);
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
            let watch = Arc::new(Watch {
                memory,
                size: allocation,
                shadow,
                baseline,
                states,
                baselined,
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

type ClaimedPage = (usize, Vec<(u64, u64)>, Vec<u8>);

struct PageScan {
    page: usize,
    segments: Vec<(u64, Vec<u8>)>,
}

fn snapshot_range(claimed: &[ClaimedPage], start: u64, length: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(length);
    let mut position = start;
    let end = start.checked_add(length as u64)?;
    while position < end {
        let page = usize::try_from(position / platform::page_size()).ok()?;
        let index = claimed
            .binary_search_by_key(&page, |(candidate, _, _)| *candidate)
            .ok()?;
        let (_, _, snapshot) = &claimed[index];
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
) -> Option<PageScan> {
    let start = page as u64 * platform::page_size();
    let end = (start + platform::page_size()).min(watch.size);
    let length = usize::try_from(end - start).unwrap_or(0);
    if length == 0 {
        return None;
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
                collect_diff(shadow, reference, slow_first, 0, &mut spans);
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
            let slow = if !plan.cached || (plan.ranges.is_empty() && !plan.proven) {
                vec![(start, end)]
            } else {
                plan.ranges
            };
            if !slow.is_empty() && !watch.baseline_seeded(page) {
                if slow.len() == 1 && slow[0] == (start, end) {
                    seed_pages.push(page);
                } else {
                    watch.seed_ranges(page, &slow, &mappings);
                }
            }
            claimed_pages.push((page, slow, first));
        }
        watch.baseline.commit_pages(&seed_pages);
        watch.seed_pages(&seed_pages, &mappings);
        watch.shadow.open_pages(&unstable);
        for page in unstable {
            watch.queue_dirty(page);
        }
        claimed = claimed_pages;
    }
    claimed.sort_unstable_by_key(|(page, _, _)| *page);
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
                        .filter_map(|(page, slow, snapshot)| {
                            scan_page(watch, mappings, *page, slow, snapshot)
                        })
                        .collect::<Vec<PageScan>>()
                }));
            }
            handles
                .into_iter()
                .flat_map(|handle| {
                    handle
                        .join()
                        .expect("lampas watch page scan worker must not panic")
                })
                .collect()
        })
    } else {
        claimed
            .iter()
            .filter_map(|(page, slow, snapshot)| scan_page(watch, &mappings, *page, slow, snapshot))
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
        let mut reprotect = Vec::new();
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
                    reprotect.push(page);
                    if watch.baseline_seeded(page) {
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
        watch.shadow.discard_pages(&reprotect);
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn real_allocation() -> Box<[u8; 4096]> {
        Box::new([0u8; 4096])
    }

    #[test]
    fn host_writes_reach_the_real_mapping_across_map_and_finish() {
        let memory = ObjectId::from_raw(0x7f00_1001);
        let mut real = real_allocation();
        for round in 0..4u8 {
            let shadow = map(memory, 4096, 0, 4096, real.as_mut_ptr() as usize).unwrap();
            unsafe { std::ptr::write_volatile(shadow as *mut u8, 0xa0 + round) };
            let sweep = finish(memory);
            assert!(!sweep.writes().is_empty());
            assert_eq!(real[0], 0xa0 + round);
        }
        assert!(find(memory).is_none());
    }

    #[test]
    fn concurrent_map_and_finish_leave_no_orphan_watch() {
        let memory = ObjectId::from_raw(0x7f00_1002);
        let real = real_allocation();
        let address = real.as_ptr() as usize;
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(move || {
                    for _ in 0..200 {
                        if map(memory, 4096, 0, 4096, address).is_some() {
                            finish(memory);
                        }
                    }
                });
            }
            scope.spawn(|| {
                for _ in 0..400 {
                    let _ = scan();
                }
            });
        });
        finish(memory);
        assert!(find(memory).is_none());
        assert!(
            !registry()
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .values()
                .any(|watch| watch.memory == memory)
        );
    }

    #[test]
    fn snapshot_range_reads_across_page_boundaries() {
        let page = platform::page_size() as usize;
        let claimed = vec![
            (0usize, Vec::new(), vec![0x11u8; page]),
            (1usize, Vec::new(), vec![0x22u8; page]),
        ];
        let bytes = snapshot_range(&claimed, (page - 4) as u64, 8).expect("snapshot range");
        assert_eq!(&bytes[..4], &[0x11; 4]);
        assert_eq!(&bytes[4..], &[0x22; 4]);
        assert!(snapshot_range(&claimed, 0, page * 3).is_none());
    }

    #[test]
    fn baseline_store_skips_unseeded_pages_and_updates_seeded_pages() {
        let memory = ObjectId::from_raw(0x7f00_1008);
        let mut real = real_allocation();
        let shadow = map(memory, 4096, 0, 4096, real.as_mut_ptr() as usize).unwrap();
        let watch = find(memory).expect("watch");
        store_baseline(&watch, 0, &[0xa5; 16]);
        {
            let _critical = fault_critical();
            let mappings = watch
                .mappings
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            watch.seed_page(0, &mappings);
        }
        store_baseline(&watch, 0, &[0x5a; 16]);
        assert_eq!(unsafe { *watch.baseline.ops().add(0) }, 0x5a);
        unsafe { std::ptr::write_volatile(shadow as *mut u8, 0x11) };
        let _ = finish(memory);
    }

    #[test]
    fn mixed_page_scan_uses_baseline_only_for_device_ranges() {
        let memory = ObjectId::from_raw(0x7f00_1009);
        let mut real = real_allocation();
        let shadow = map(memory, 4096, 0, 4096, real.as_mut_ptr() as usize).unwrap();
        unsafe { std::ptr::write_bytes(shadow as *mut u8, 0xaa, 4096) };
        let watch = find(memory).expect("watch");
        let mappings = watch
            .mappings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        {
            let _critical = fault_critical();
            watch.seed_ranges(0, &[(1000, 1016)], &mappings);
        }
        let snapshot = read_shadow(memory, 0, 4096).expect("snapshot");
        let scan = scan_page(&watch, &mappings, 0, &[(1000, 1016)], &snapshot).expect("page scan");
        let mut cursor = 0u64;
        for (base, bytes) in &scan.segments {
            assert_eq!(*base, cursor);
            assert!(bytes.iter().all(|byte| *byte == 0xaa));
            cursor = base.saturating_add(bytes.len() as u64);
        }
        assert_eq!(cursor, 4096);
        let _ = finish(memory);
        crate::writerproof::forget(memory);
    }

    #[test]
    fn adding_alias_invalidates_page_baseline() {
        let memory = ObjectId::from_raw(0x7f00_100a);
        let mut real = real_allocation();
        let shadow = map(memory, 4096, 0, 4096, real.as_mut_ptr() as usize).unwrap();
        unsafe { std::ptr::write_volatile(shadow as *mut u8, 0x77) };
        crate::writerproof::note_write(memory, 0, 16);
        let watch = find(memory).expect("watch");
        assert!(watch.baseline_seeded(0));
        let _alias = map(memory, 4096, 0, 4096, real.as_mut_ptr() as usize).expect("alias");
        assert!(!watch.baseline_seeded(0));
        let _ = finish(memory);
        crate::writerproof::forget(memory);
    }

    #[test]
    fn borrowed_shadow_matches_read_shadow() {
        let memory = ObjectId::from_raw(0x7f00_1006);
        let mut real = real_allocation();
        let shadow = map(memory, 4096, 0, 4096, real.as_mut_ptr() as usize).unwrap();
        unsafe { std::ptr::write_volatile(shadow as *mut u8, 0x5a) };
        let borrowed = with_shadow(memory, 0, 1, |bytes| bytes.map(<[u8]>::to_vec));
        assert_eq!(borrowed, read_shadow(memory, 0, 1));
        assert_eq!(borrowed.as_deref(), Some(&[0x5a][..]));
        assert!(!with_shadow(memory, 4095, 2, |bytes| bytes.is_some()));
        let _ = finish(memory);
    }

    #[test]
    fn large_mapping_preserves_page_writes_and_alias() {
        const PAGE: usize = 4096;
        const PAGES: usize = 16 * 1024;
        const SIZE: usize = PAGE * PAGES;
        let memory = ObjectId::from_raw(0x7f00_1005);
        let mut real = vec![0u8; SIZE];
        let shadow = map(
            memory,
            SIZE as u64,
            0,
            SIZE as u64,
            real.as_mut_ptr() as usize,
        )
        .expect("large watch mapping");
        let base = shadow as *mut u8;
        let value = |page: usize| ((page % 251) + 1) as u8;
        for page in 0..PAGES {
            unsafe { std::ptr::write_volatile(base.add(page * PAGE), value(page)) };
        }
        {
            let watch = find(memory).expect("large watch");
            let _critical = fault_critical();
            let ops = watch.shadow.ops();
            for page in [0, PAGES / 2, PAGES - 1] {
                assert_eq!(unsafe { *ops.add(page * PAGE) }, value(page));
            }
        }
        let before = crate::writerproof::totals();
        let sweep = scan();
        let after = crate::writerproof::totals();
        eprintln!(
            "large watch pages={PAGES} writes={} slowPages={} slowBytes={} nanos={}",
            sweep.writes().len(),
            after.slow_pages.saturating_sub(before.slow_pages),
            after.slow_bytes.saturating_sub(before.slow_bytes),
            after.nanos.saturating_sub(before.nanos)
        );
        assert!(sweep.writes().len() >= PAGES);
        for page in [0, PAGES / 2, PAGES - 1] {
            assert_eq!(real[page * PAGE], value(page));
        }
        let _ = finish(memory);
        assert!(find(memory).is_none());
    }

    #[test]
    fn atomic_host_word_writes_are_never_observed_torn() {
        const SIZE: usize = 64 * 1024;
        const LIGHT: u64 = 0xaaaa_aaaa_aaaa_aaaa;
        const DARK: u64 = 0x5555_5555_5555_5555;
        let memory = ObjectId::from_raw(0x7f00_1003);
        let mut real = vec![0u8; SIZE];
        let shadow = map(
            memory,
            SIZE as u64,
            0,
            SIZE as u64,
            real.as_mut_ptr() as usize,
        )
        .expect("watch mapping");
        let pointer = shadow as usize;
        let running = AtomicBool::new(true);
        let started = AtomicBool::new(false);
        let observed = AtomicUsize::new(0);
        let torn = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut flip = false;
                while running.load(Ordering::Relaxed) {
                    let word = if flip { LIGHT } else { DARK };
                    unsafe { (pointer as *mut u64).write_volatile(word) };
                    flip = !flip;
                    started.store(true, Ordering::Release);
                }
            });
            scope.spawn(|| {
                while !started.load(Ordering::Acquire) {
                    std::hint::spin_loop();
                }
                for _ in 0..1_000 {
                    for (written_memory, start, bytes) in scan().writes() {
                        if *written_memory != memory || *start != 0 || bytes.len() < 8 {
                            continue;
                        }
                        observed.fetch_add(1, Ordering::Relaxed);
                        let word = u64::from_le_bytes(bytes[..8].try_into().expect("word"));
                        if word != LIGHT && word != DARK {
                            torn.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                running.store(false, Ordering::Release);
            });
        });
        for _ in 0..4 {
            let _ = scan();
        }
        let _ = finish(memory);
        assert!(observed.load(Ordering::Relaxed) > 0);
        assert_eq!(torn.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn repeated_fault_on_a_scanned_page_stays_handled() {
        let memory = ObjectId::from_raw(0x7f00_100c);
        let mut real = real_allocation();
        let shadow = map(memory, 4096, 0, 4096, real.as_mut_ptr() as usize).unwrap();
        let watch = find(memory).expect("watch");
        unsafe { std::ptr::write_volatile(shadow as *mut u8, 0) };
        {
            let _critical = fault_critical();
            watch.states[0].store(SCANNING, Ordering::Release);
            watch.shadow.seal_all();
        }
        assert!(faulted(shadow));
        assert_eq!(watch.states[0].load(Ordering::Acquire), DIRTY);
        assert!(faulted(shadow));
        unsafe { std::ptr::write_volatile(shadow as *mut u8, 0x5a) };
        let sweep = finish(memory);
        assert_eq!(real[0], 0x5a);
        assert!(sweep.writes().iter().any(|(written, start, bytes)| {
            *written == memory && *start == 0 && bytes.first() == Some(&0x5a)
        }));
        crate::writerproof::forget(memory);
    }

    #[test]
    fn concurrent_host_payloads_converge_after_the_writer_stops() {
        const SIZE: usize = 64 * 1024;
        const PAYLOAD: usize = 512;
        let memory = ObjectId::from_raw(0x7f00_1004);
        let mut real = vec![0u8; SIZE];
        let shadow = map(
            memory,
            SIZE as u64,
            0,
            SIZE as u64,
            real.as_mut_ptr() as usize,
        )
        .expect("watch mapping");
        let pointer = shadow as usize;
        let running = AtomicBool::new(true);
        let started = AtomicBool::new(false);
        let final_light = AtomicBool::new(false);
        let observed = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let light = [0xaau8; PAYLOAD];
                let dark = [0x55u8; PAYLOAD];
                let mut flip = false;
                while running.load(Ordering::Relaxed) {
                    let source = if flip { &light } else { &dark };
                    unsafe {
                        std::ptr::copy_nonoverlapping(source.as_ptr(), pointer as *mut u8, PAYLOAD);
                    }
                    final_light.store(flip, Ordering::Release);
                    flip = !flip;
                    started.store(true, Ordering::Release);
                }
            });
            scope.spawn(|| {
                while !started.load(Ordering::Acquire) {
                    std::hint::spin_loop();
                }
                for _ in 0..1_000 {
                    for (written_memory, start, bytes) in scan().writes() {
                        if *written_memory == memory && *start == 0 && bytes.len() >= PAYLOAD {
                            observed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                running.store(false, Ordering::Release);
            });
        });
        let expected = if final_light.load(Ordering::Acquire) {
            0xaa
        } else {
            0x55
        };
        for _ in 0..64 {
            let _ = scan();
            if real[..PAYLOAD].iter().all(|byte| *byte == expected) {
                break;
            }
        }
        let _ = finish(memory);
        assert!(observed.load(Ordering::Relaxed) > 0);
        assert!(real[..PAYLOAD].iter().all(|byte| *byte == expected));
        assert!(find(memory).is_none());
    }
}
