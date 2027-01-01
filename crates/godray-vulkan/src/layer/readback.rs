use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use ash::vk::{self, Handle};
use godray_core::ObjectId;
use godray_format::{ContentStream, ids};
use godray_image::{AspectLayout, ImageAspect, PixelFormat};
use godray_model::Record;
use godray_model::vulkan::layout::{
    LayoutRange, REMAINING_ARRAY_LAYERS, REMAINING_MIP_LEVELS, UNDEFINED_LAYOUT,
};
use godray_model::vulkan::{
    Content, ContentLayer, ContentSamples, ContentStage, SparseRange, SubresourceRange,
};

use crate::layer::ffi::{DeviceNext, InstanceNext};
use crate::layer::memory::HostMemory;
use crate::layer::state::DeviceFeatures;
use crate::layer::state::tables;

const SUBRESOURCE_ALIGNMENT: u64 = 16;
const STAGING_TIERS: [u64; 4] = [4 << 20, 16 << 20, 64 << 20, 256 << 20];
const STAGING_MAX_BLOCKS: u64 = 8;
const FENCE_TIMEOUT_NANOSECONDS: u64 = 10_000_000_000;
const STAGING_BUDGET_BYTES: u64 = 1 << 30;

pub const STAGING_BUDGET_MEGABYTES: u64 = STAGING_BUDGET_BYTES >> 20;

pub enum Staged {
    Ready(Pending),
    Deferred,
}

#[derive(Clone, Copy, Debug)]
pub struct BufferRequest {
    pub id: ObjectId,
    pub buffer: vk::Buffer,
    pub size: u64,
    pub host_read: Option<(vk::DeviceMemory, u64)>,
}

#[derive(Clone, Debug)]
pub struct MemoryRequest {
    pub id: ObjectId,
    pub memory: vk::DeviceMemory,
    pub ranges: Vec<(u64, u64)>,
}

#[derive(Clone, Copy)]
struct MemoryChunk {
    id: ObjectId,
    memory: vk::DeviceMemory,
    range_offset: u64,
    index: usize,
}

struct Plan {
    buffers: Vec<Placement<BufferRequest>>,
    images: Vec<Placement<ImageRequest>>,
    memories: Vec<Placement<MemoryChunk>>,
    total: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route {
    Device,
    Host,
}

#[derive(Clone)]
pub struct ImageRequest {
    pub id: ObjectId,
    pub image: vk::Image,
    pub vk_format: vk::Format,
    pub format: PixelFormat,
    pub aspect: ImageAspect,
    pub layout: AspectLayout,
    pub extent: [u32; 3],
    pub mip_levels: u32,
    pub array_layers: u32,
    pub samples: u32,
    pub sampled: bool,
    pub mutable: bool,
    pub device: Vec<LayoutRange>,
    pub host: Vec<LayoutRange>,
    pub memory: Option<HostMemory>,
    pub android: Option<usize>,
    pub sampled_migration: Option<u64>,
    pub relay_acquire: Option<crate::layer::state::AcquiredSemaphore>,
    pub subresources: Option<Arc<godray_model::vulkan::LinearImageMemory>>,
    pub host_unreachable: bool,
}

impl ImageRequest {
    fn content_layouts(&self) -> impl Iterator<Item = LayoutRange> + '_ {
        self.device.iter().chain(self.host.iter()).copied()
    }
}

pub struct Snapshot {
    pub device: vk::Device,
    pub device_index: usize,
    pub ash: Arc<ash::Device>,
    pub next: Arc<DeviceNext>,
    pub instance: InstanceNext,
    pub physical_device: vk::PhysicalDevice,
    pub queue: vk::Queue,
    pub family: u32,
    pub graphics: bool,
    pub features: DeviceFeatures,
    pub buffers: Vec<BufferRequest>,
    pub images: Vec<ImageRequest>,
    pub memories: Vec<MemoryRequest>,
}

pub struct Captured {
    pub content: Content,
    pub layouts: Vec<LayoutRange>,
    pub completeness: godray_model::vulkan::Completeness,
}

pub struct CaptureJob {
    pub snapshots: Vec<Snapshot>,
    pub queries: Vec<crate::layer::query::Request>,
    pub warnings: Vec<String>,
    pub stage: ContentStage,
    pub frame_index: u32,
    pub terminal: bool,
    pub instance_pointers: Vec<(ObjectId, u64, u64)>,
    pub dgc_tokens: Vec<crate::layer::state::DgcTokenRange>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct SlotId {
    pub device: usize,
    pub family: u32,
    pub index: usize,
}

#[derive(Clone)]
struct Placement<T> {
    request: T,
    route: Route,
    mip_level: u32,
    array_layer: u32,
    sample: u32,
    size: u64,
    block: usize,
    block_offset: u64,
    segments: Vec<(u64, u64)>,
}

impl<T> Placement<T> {
    fn full_segments(size: u64) -> Vec<(u64, u64)> {
        if size == 0 {
            Vec::new()
        } else {
            vec![(0, size)]
        }
    }
}

struct ImageGroup<'a> {
    request: &'a ImageRequest,
    placements: Vec<&'a Placement<ImageRequest>>,
    aspects: Vec<ImageAspect>,
    device: Vec<LayoutRange>,
    host: Vec<LayoutRange>,
}

impl ImageGroup<'_> {
    fn has_device(&self) -> bool {
        !self.device.is_empty()
    }

    fn route(&self, route: Route) -> impl Iterator<Item = &Placement<ImageRequest>> {
        self.placements
            .iter()
            .filter(move |placement| placement.route == route)
            .copied()
    }

    fn contents(&self) -> Vec<LayoutRange> {
        let mut layouts: Vec<LayoutRange> = self
            .placements
            .iter()
            .flat_map(|placement| placement.request.content_layouts())
            .collect();
        layouts.sort_by_key(layout_key);
        layouts.dedup();
        layouts
    }
}

fn layout_key(layout: &LayoutRange) -> (u32, u32, u32) {
    (
        layout.range.aspect,
        layout.range.base_mip_level,
        layout.range.base_array_layer,
    )
}

struct Staging {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    host_coherent: bool,
    size: u64,
}

struct CommandSlot {
    pool: vk::CommandPool,
    buffer: vk::CommandBuffer,
    fence: vk::Fence,
    descriptors: vk::DescriptorPool,
}

pub const SLOT_FREE: u8 = 0;
pub const SLOT_RECORDING: u8 = 1;
pub const SLOT_GPU_IN_FLIGHT: u8 = 2;
pub const SLOT_READING: u8 = 3;

pub type SlotState = Arc<std::sync::atomic::AtomicU8>;

fn slot_state(state: &SlotState) -> u8 {
    state.load(std::sync::atomic::Ordering::Acquire)
}

fn slot_transition(state: &SlotState, next: u8) {
    state.store(next, std::sync::atomic::Ordering::Release);
}

struct Slot {
    stagings: Vec<Staging>,
    commands: Option<CommandSlot>,
    pending_views: Vec<vk::ImageView>,
    pending_buffers: Vec<vk::Buffer>,
    pending_samplers: Vec<vk::Sampler>,
    pending_conversions: Vec<vk::SamplerYcbcrConversion>,
    state: SlotState,
    poisoned: bool,
}

impl Slot {
    fn suits(&self, sizes: &[u64]) -> bool {
        slot_state(&self.state) == SLOT_FREE
            && !self.poisoned
            && self.stagings.len() >= sizes.len()
            && sizes
                .iter()
                .enumerate()
                .all(|(index, size)| self.stagings[index].size >= *size)
    }

    fn bytes(&self) -> u64 {
        self.stagings
            .iter()
            .map(|staging| staging.size)
            .fold(0u64, u64::saturating_add)
    }
}

pub struct Domain {
    pools: HashMap<(usize, u32), Pool>,
    executor: Option<crate::layer::executor::Executor>,
    issued_sequence: u64,
    content_sequence: u64,
    discarded: BTreeSet<u64>,
    content_snapshots: u64,
    readback_bytes: u64,
    content_nanos: u64,
}

impl Domain {
    pub fn new() -> Self {
        Self {
            pools: HashMap::new(),
            executor: None,
            issued_sequence: 0,
            content_sequence: 0,
            discarded: BTreeSet::new(),
            content_snapshots: 0,
            readback_bytes: 0,
            content_nanos: 0,
        }
    }

    fn account(&mut self, elapsed: std::time::Duration) {
        self.content_nanos = self
            .content_nanos
            .saturating_add(elapsed.as_nanos().min(u128::from(u64::MAX)) as u64);
    }

    pub fn counters(&self) -> (u64, u64, u64) {
        (
            self.content_snapshots,
            self.readback_bytes,
            self.content_nanos,
        )
    }

    pub fn discard(&mut self, sequence: u64) {
        self.discarded.insert(sequence);
    }

    pub fn read_controls(
        &self,
        hazard: impl Fn(&crate::layer::executor::Flight) -> bool,
    ) -> Vec<Arc<crate::layer::executor::ReadControl>> {
        match self.executor.as_ref() {
            Some(executor) => executor.shared().referencing(hazard),
            None => Vec::new(),
        }
    }

    pub fn stage_job(
        &mut self,
        job: CaptureJob,
        warnings: Vec<String>,
    ) -> Option<(u64, Vec<crate::layer::timelines::SemaphoreReplacement>)> {
        let started = std::time::Instant::now();
        self.drain_content();
        let version = self.issued_sequence;
        self.issued_sequence = self.issued_sequence.saturating_add(1);
        let stage = job.stage;
        let mut pending = Pending::new(stage, job.frame_index, tables().content_stream());
        let mut messages = job.warnings;
        messages.extend(warnings);
        let memory_maps = tables().memory_maps_read();
        let mut relay_replacements = Vec::new();
        for snapshot in &job.snapshots {
            let key = (snapshot.device.as_raw() as usize, snapshot.family);
            loop {
                let busy = self
                    .pools
                    .values()
                    .map(Pool::busy_bytes)
                    .fold(0u64, u64::saturating_add);
                let pool = self.pools.entry(key).or_default();
                match snapshot.stage(
                    pool,
                    &memory_maps.memory_maps,
                    stage,
                    job.frame_index,
                    version,
                    job.terminal,
                    &mut messages,
                    busy,
                ) {
                    Staged::Ready(mut staged) => {
                        relay_replacements.append(&mut staged.relay_replacements);
                        pending.merge(staged);
                        break;
                    }
                    Staged::Deferred => {
                        if !self.content_in_flight() {
                            messages.push(format!(
                                "content snapshot on vk device 0x{:x} needed more than the {} MiB staging budget in one frame, so the capture exceeded it instead of waiting for readbacks that were not in flight",
                                snapshot.device.as_raw(),
                                STAGING_BUDGET_MEGABYTES
                            ));
                            let pool = self.pools.entry(key).or_default();
                            let Staged::Ready(mut staged) = snapshot.stage(
                                pool,
                                &memory_maps.memory_maps,
                                stage,
                                job.frame_index,
                                version,
                                job.terminal,
                                &mut messages,
                                0,
                            ) else {
                                unreachable!("godray staging without a budget always proceeds");
                            };
                            relay_replacements.append(&mut staged.relay_replacements);
                            pending.merge(staged);
                            break;
                        }
                        self.wait_earliest();
                    }
                }
            }
        }
        drop(memory_maps);
        pending.warnings = messages;
        pending.sequence = version;
        let executor = self
            .executor
            .get_or_insert_with(crate::layer::executor::Executor::new);
        let sequence = executor.submit(pending);
        self.account(started.elapsed());
        Some((sequence, relay_replacements))
    }

    fn wait_earliest(&mut self) {
        let sequence = self.content_sequence;
        let Some(executor) = self.executor.as_mut() else {
            return;
        };
        if let Some(resolved) = executor.wait(sequence) {
            self.content_sequence = sequence.saturating_add(1);
            self.append_resolved(resolved);
        }
    }

    fn content_in_flight(&self) -> bool {
        self.executor
            .as_ref()
            .is_some_and(|executor| executor.next_sequence() > self.content_sequence)
    }

    pub fn blocking_readbacks(
        &self,
        queue: usize,
    ) -> Vec<Arc<crate::layer::executor::ReadControl>> {
        match self.executor.as_ref() {
            Some(executor) => executor.shared().blocking_reads(queue),
            None => Vec::new(),
        }
    }

    pub fn drain_content(&mut self) {
        let started = std::time::Instant::now();
        let mut drained = 0usize;
        loop {
            let sequence = self.content_sequence;
            let Some(executor) = self.executor.as_mut() else {
                break;
            };
            let Some(resolved) = executor.take(sequence) else {
                break;
            };
            self.content_sequence = sequence.saturating_add(1);
            self.append_resolved(resolved);
            drained = drained.saturating_add(1);
        }
        if drained > 0 {
            self.account(started.elapsed());
        }
    }

    pub fn join_content(&mut self) {
        let last = match self.executor.as_ref() {
            Some(executor) => executor.next_sequence(),
            None => return,
        };
        while self.content_sequence < last {
            let sequence = self.content_sequence;
            let Some(executor) = self.executor.as_mut() else {
                break;
            };
            let Some(resolved) = executor.wait(sequence) else {
                break;
            };
            self.content_sequence = sequence.saturating_add(1);
            self.append_resolved(resolved);
        }
        self.drain_content();
    }

    fn append_resolved(&mut self, resolved: crate::layer::executor::Resolved) {
        let crate::layer::executor::Resolved {
            sequence,
            warnings,
            slots,
            poisoned,
            bytes,
        } = resolved;
        for slot in &slots {
            if let Some(pool) = self.pools.get_mut(&(slot.device, slot.family)) {
                pool.release(slot.index);
            }
        }
        for slot in &poisoned {
            if let Some(pool) = self.pools.get_mut(&(slot.device, slot.family)) {
                pool.poison(slot.index);
            }
        }
        if !poisoned.is_empty() {
            crate::layer::dirty::clear_full_start();
        }
        let discarded = self.discarded.remove(&sequence);
        for message in warnings {
            crate::layer::state::warning_now(message);
        }
        if discarded || bytes == 0 {
            return;
        }
        self.content_snapshots = self.content_snapshots.saturating_add(1);
        self.readback_bytes = self.readback_bytes.saturating_add(bytes);
    }

    pub fn detach(&mut self) {
        if let Some(executor) = self.executor.as_mut() {
            executor.detach();
        }
    }

    pub fn release(&mut self) {
        let registry = tables().registry_read();
        for ((device, _), pool) in std::mem::take(&mut self.pools) {
            if let Some(data) = registry.devices.get(&device) {
                pool.destroy(&data.ash);
            }
        }
        drop(registry);
        self.executor = None;
        self.issued_sequence = 0;
        self.content_sequence = 0;
        self.discarded.clear();
        self.content_snapshots = 0;
        self.readback_bytes = 0;
        self.content_nanos = 0;
    }
}

pub fn readback() -> std::sync::MutexGuard<'static, Domain> {
    domain()
        .get_or_init(|| std::sync::Mutex::new(Domain::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn domain() -> &'static std::sync::OnceLock<std::sync::Mutex<Domain>> {
    static DOMAIN: std::sync::OnceLock<std::sync::Mutex<Domain>> = std::sync::OnceLock::new();
    &DOMAIN
}

pub fn shutdown() {
    let Some(domain) = domain().get() else {
        return;
    };
    let mut domain = domain
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    domain.detach();
}

#[derive(Default)]
pub struct Pool {
    slots: Vec<Slot>,
    extractor: Option<Result<godray_multisample::Extractor, ()>>,
    sampled_extractor: Option<Result<godray_multisample::SampledExtractor, ()>>,
}

impl Pool {
    fn extractor(&mut self, device: &ash::Device) -> Option<&godray_multisample::Extractor> {
        self.extractor
            .get_or_insert_with(|| godray_multisample::Extractor::create(device).map_err(|_| ()))
            .as_ref()
            .ok()
    }

    fn sampled_extractor(
        &mut self,
        device: &ash::Device,
    ) -> Option<&godray_multisample::SampledExtractor> {
        self.sampled_extractor
            .get_or_insert_with(|| {
                godray_multisample::SampledExtractor::create(device).map_err(|_| ())
            })
            .as_ref()
            .ok()
    }

    pub fn release(&mut self, index: usize) {
        if let Some(slot) = self.slots.get_mut(index) {
            slot_transition(&slot.state, SLOT_FREE);
        }
    }

    pub fn poison(&mut self, index: usize) {
        if let Some(slot) = self.slots.get_mut(index) {
            slot.poisoned = true;
            slot_transition(&slot.state, SLOT_FREE);
        }
    }

    pub fn busy_bytes(&self) -> u64 {
        self.slots
            .iter()
            .filter(|slot| slot_state(&slot.state) != SLOT_FREE && !slot.poisoned)
            .map(Slot::bytes)
            .fold(0u64, u64::saturating_add)
    }

    pub fn total_bytes(&self) -> u64 {
        self.slots
            .iter()
            .flat_map(|slot| &slot.stagings)
            .map(|staging| staging.size)
            .fold(0u64, u64::saturating_add)
    }

    fn take_evictable(&mut self, excess: u64) -> Vec<Slot> {
        let mut evicted = Vec::new();
        let mut remaining = excess;
        for index in 0..self.slots.len() {
            if remaining == 0 {
                break;
            }
            let slot = &self.slots[index];
            if slot_state(&slot.state) != SLOT_FREE || slot.poisoned || slot.stagings.is_empty() {
                continue;
            }
            let released = slot
                .stagings
                .iter()
                .map(|staging| staging.size)
                .fold(0u64, u64::saturating_add);
            evicted.push(std::mem::replace(
                &mut self.slots[index],
                Slot {
                    stagings: Vec::new(),
                    commands: None,
                    pending_views: Vec::new(),
                    pending_buffers: Vec::new(),
                    pending_samplers: Vec::new(),
                    pending_conversions: Vec::new(),
                    state: Arc::new(std::sync::atomic::AtomicU8::new(SLOT_FREE)),
                    poisoned: false,
                },
            ));
            remaining = remaining.saturating_sub(released);
        }
        evicted
    }

    fn has_suitable(&self, sizes: &[u64]) -> bool {
        self.slots.iter().any(|slot| slot.suits(sizes))
    }

    fn claim(&mut self, sizes: &[u64]) -> Option<usize> {
        let index = self.slots.iter().position(|slot| slot.suits(sizes))?;
        slot_transition(&self.slots[index].state, SLOT_RECORDING);
        Some(index)
    }

    pub fn destroy(self, device: &ash::Device) {
        if let Some(Ok(extractor)) = &self.extractor {
            extractor.destroy(device);
        }
        if let Some(Ok(extractor)) = &self.sampled_extractor {
            extractor.destroy(device);
        }
        for slot in self.slots {
            if slot.poisoned {
                continue;
            }
            for staging in slot.stagings {
                unsafe {
                    device.destroy_buffer(staging.buffer, None);
                    device.free_memory(staging.memory, None);
                }
            }
            for view in slot.pending_views {
                unsafe { device.destroy_image_view(view, None) };
            }
            for buffer in slot.pending_buffers {
                unsafe { device.destroy_buffer(buffer, None) };
            }
            for sampler in slot.pending_samplers {
                unsafe { device.destroy_sampler(sampler, None) };
            }
            for conversion in slot.pending_conversions {
                unsafe { device.destroy_sampler_ycbcr_conversion(conversion, None) };
            }
            if let Some(commands) = slot.commands {
                unsafe {
                    device.destroy_fence(commands.fence, None);
                    device.destroy_descriptor_pool(commands.descriptors, None);
                    device.destroy_command_pool(commands.pool, None);
                }
            }
        }
    }
}

#[derive(Clone)]
pub enum PieceSource {
    Device { block: usize, offset: u64 },
    Bytes { bytes: Arc<Vec<u8>>, offset: u64 },
    Key { key: crate::layer::dedup::KeyToken },
}

#[derive(Clone)]
pub struct Piece {
    pub start: u64,
    pub len: u64,
    pub source: PieceSource,
}

#[derive(Clone)]
pub struct PieceSet {
    pub size: u64,
    pub pieces: Vec<Piece>,
}

impl PieceSet {
    fn single(size: u64, source: PieceSource) -> Self {
        let pieces = if size == 0 {
            Vec::new()
        } else {
            vec![Piece {
                start: 0,
                len: size,
                source,
            }]
        };
        Self { size, pieces }
    }

    fn device(size: u64, block: usize, offset: u64) -> Self {
        Self::single(size, PieceSource::Device { block, offset })
    }

    fn bytes(size: u64, bytes: Arc<Vec<u8>>) -> Self {
        Self::single(size, PieceSource::Bytes { bytes, offset: 0 })
    }

    fn keys(size: u64, spans: &[crate::layer::dirty::BaselineSpan]) -> Self {
        let mut pieces = Vec::with_capacity(spans.len());
        let mut cursor = 0u64;
        for span in spans {
            pieces.push(Piece {
                start: cursor,
                len: span.len,
                source: PieceSource::Key { key: span.key },
            });
            cursor = cursor.saturating_add(span.len);
        }
        Self { size, pieces }
    }

    fn complete(&self) -> bool {
        let mut cursor = 0u64;
        for piece in &self.pieces {
            if piece.start != cursor {
                return false;
            }
            cursor = cursor.saturating_add(piece.len);
        }
        cursor == self.size
    }

    fn has_device(&self) -> bool {
        self.pieces
            .iter()
            .any(|piece| matches!(piece.source, PieceSource::Device { .. }))
    }

    fn key_source(&self, start: u64, len: u64) -> Option<crate::layer::dedup::KeyToken> {
        let end = start.checked_add(len)?;
        let mut found = None;
        for piece in self
            .pieces
            .iter()
            .filter(|piece| piece.start < end && piece.start + piece.len > start)
        {
            let key = piece.source.key()?;
            if piece.start != start || piece.len != len || found.is_some() {
                return None;
            }
            found = Some(key);
        }
        found
    }
}

impl PieceSource {
    fn key(&self) -> Option<crate::layer::dedup::KeyToken> {
        match self {
            Self::Key { key } => Some(*key),
            Self::Device { .. } | Self::Bytes { .. } => None,
        }
    }
}

pub struct Item {
    captured: Captured,
    layers: Vec<Option<PieceSet>>,
    buffer_pieces: Option<PieceSet>,
    gaps: Vec<godray_model::vulkan::ContentGap>,
    terminal: bool,
    image_keys: Vec<(u32, u32, u32, u32)>,
    baseline: Vec<BaselineRun>,
    claims: Vec<crate::layer::dirty::DirtyClaim>,
}

fn aspect_key(aspect: ImageAspect) -> u32 {
    aspect as u32
}

fn compose_pieces(
    total: u64,
    segments: &[(u64, u64)],
    copied: impl Fn(u64, u64) -> PieceSource,
    baseline: impl Fn(u64, u64) -> Vec<crate::layer::dirty::BaselineSpan>,
) -> PieceSet {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut cursor = 0u64;
    for &(start, len) in segments {
        if len == 0 {
            continue;
        }
        if start > cursor {
            let mut covered = cursor;
            for slice in baseline(cursor, start - cursor) {
                pieces.push(Piece {
                    start: covered,
                    len: slice.len,
                    source: PieceSource::Key { key: slice.key },
                });
                covered += slice.len;
            }
            assert!(
                covered == start,
                "godray baseline coverage must fully span the clean region a copy plan skipped"
            );
        }
        pieces.push(Piece {
            start,
            len,
            source: copied(start, len),
        });
        cursor = start + len;
    }
    if total > cursor {
        let mut covered = cursor;
        for slice in baseline(cursor, total - cursor) {
            pieces.push(Piece {
                start: covered,
                len: slice.len,
                source: PieceSource::Key { key: slice.key },
            });
            covered += slice.len;
        }
        assert!(
            covered == total,
            "godray baseline coverage must fully span the clean region a copy plan skipped"
        );
    }
    let set = PieceSet {
        size: total,
        pieces,
    };
    assert!(
        set.complete(),
        "godray stitched content must cover its full extent from copied segments and baseline bytes"
    );
    set
}

fn pieces_cover(set: &PieceSet, start: u64, len: u64) -> bool {
    let Some(end) = start.checked_add(len) else {
        return false;
    };
    let mut cursor = start;
    for piece in &set.pieces {
        if cursor >= end {
            return true;
        }
        let Some(piece_end) = piece.start.checked_add(piece.len) else {
            return false;
        };
        if piece_end <= cursor {
            continue;
        }
        if piece.start > cursor {
            return false;
        }
        cursor = piece_end.min(end);
    }
    cursor >= end
}

fn compose_sparse_pieces(
    total: u64,
    segments: &[(u64, u64)],
    copied: impl Fn(u64, u64) -> PieceSource,
) -> PieceSet {
    let mut pieces = Vec::with_capacity(segments.len());
    for &(start, len) in segments {
        if len == 0 {
            continue;
        }
        pieces.push(Piece {
            start,
            len,
            source: copied(start, len),
        });
    }
    PieceSet {
        size: total,
        pieces,
    }
}

impl Item {
    fn structurally_complete(&self) -> bool {
        match &self.captured.content {
            Content::Buffer { .. } => self.buffer_pieces.as_ref().is_some_and(PieceSet::complete),
            Content::Image { layers, .. } => {
                self.layers.len() == layers.len()
                    && self
                        .layers
                        .iter()
                        .all(|layer| layer.as_ref().is_some_and(PieceSet::complete))
            }
            Content::Memory { .. } => self
                .layers
                .iter()
                .all(|layer| layer.as_ref().is_some_and(PieceSet::complete)),
            Content::Alias { .. } => true,
            Content::Sparse { ranges, .. } => {
                let Some(set) = self.buffer_pieces.as_ref() else {
                    return false;
                };
                ranges
                    .iter()
                    .all(|range| pieces_cover(set, range.offset, u64::from(range.len)))
            }
        }
    }

    fn push_gap(&mut self, gap: godray_model::vulkan::ContentGap) {
        if !self.gaps.contains(&gap) {
            self.gaps.push(gap);
        }
    }

    fn completeness(&self) -> godray_model::vulkan::Completeness {
        let mut gaps = self.gaps.clone();
        if !self.structurally_complete() && gaps.is_empty() {
            gaps.push(godray_model::vulkan::ContentGap::Unexplained);
        }
        gaps.sort();
        gaps.dedup();
        godray_model::vulkan::Completeness { gaps }
    }

    fn byte_len(&self) -> u64 {
        match &self.captured.content {
            Content::Buffer { .. } => self.buffer_pieces.as_ref().map_or(0, |set| set.size),
            Content::Image { .. } | Content::Memory { .. } => self
                .layers
                .iter()
                .map(|layer| layer.as_ref().map_or(0, |set| set.size))
                .sum(),
            Content::Alias { bytes, .. } => *bytes,
            Content::Sparse { bytes, .. } => *bytes,
        }
    }

    fn has_device_content(&self) -> bool {
        if self
            .buffer_pieces
            .as_ref()
            .is_some_and(PieceSet::has_device)
        {
            return true;
        }
        self.layers.iter().flatten().any(PieceSet::has_device)
    }

    pub(crate) fn commit_claims(&mut self) {
        for claim in self.claims.drain(..) {
            claim.commit();
        }
    }

    pub(crate) fn strip_device_pieces(&mut self) {
        fn strip(set: &mut PieceSet) {
            set.pieces
                .retain(|piece| !matches!(piece.source, PieceSource::Device { .. }));
        }
        if let Some(set) = &mut self.buffer_pieces {
            strip(set);
        }
        for layer in self.layers.iter_mut().flatten() {
            strip(layer);
        }
        self.captured.completeness = self.completeness();
    }
}

pub struct BlockView {
    memory: vk::DeviceMemory,
    size: u64,
    host_coherent: bool,
}

pub struct DeviceRead {
    ash: Arc<ash::Device>,
    fence: vk::Fence,
    blocks: Vec<BlockView>,
    pub items: Vec<usize>,
    pub slot: SlotId,
    pub slot_state: SlotState,
    pub queue: vk::Queue,
    pub control: Arc<crate::layer::executor::ReadControl>,
}

struct MappedBlock {
    memory: vk::DeviceMemory,
    pointer: *mut u8,
    size: u64,
}

pub struct PreparedRead {
    ash: Arc<ash::Device>,
    blocks: Vec<MappedBlock>,
}

unsafe impl Send for PreparedRead {}
unsafe impl Sync for PreparedRead {}

impl PreparedRead {
    fn bytes(&self, block: usize, offset: u64, size: u64) -> &[u8] {
        let mapped = self
            .blocks
            .get(block)
            .expect("godray content feed names a staging block that exists");
        assert!(
            offset
                .checked_add(size)
                .is_some_and(|end| end <= mapped.size),
            "godray content feed reads past the staging block it was planned in"
        );
        unsafe { std::slice::from_raw_parts(mapped.pointer.add(offset as usize), size as usize) }
    }
}

impl Drop for PreparedRead {
    fn drop(&mut self) {
        for block in &self.blocks {
            unsafe { self.ash.unmap_memory(block.memory) };
        }
    }
}

pub struct Pending {
    pub sequence: u64,
    pub stage: ContentStage,
    pub frame_index: u32,
    pub content: Option<ContentStream>,
    pub warnings: Vec<String>,
    pub device_resources: BTreeSet<ObjectId>,
    pub memories: BTreeSet<ObjectId>,
    pub items: Vec<Option<Item>>,
    pub hosts: Vec<usize>,
    pub reads: Vec<DeviceRead>,
    pub relay_replacements: Vec<crate::layer::timelines::SemaphoreReplacement>,
}

impl Pending {
    pub fn item_count(&self) -> usize {
        self.items.len()
    }
}

pub struct Failure {
    pub message: String,
    pub abandoned: bool,
    pub slot: SlotId,
    pub items: Vec<usize>,
}

struct Recorded {
    positions: BTreeMap<ObjectId, BTreeSet<usize>>,
    memories: BTreeSet<(ObjectId, usize)>,
    extraction_gaps: Vec<(ObjectId, godray_model::vulkan::ContentGap)>,
    relay: Vec<crate::layer::timelines::SemaphoreReplacement>,
}

struct RunReader<'a> {
    pieces: Option<&'a PieceSet>,
    prepared: Option<&'a PreparedRead>,
}

impl<'a> RunReader<'a> {
    fn len(&self) -> u64 {
        self.pieces.map_or(0, |set| set.size)
    }

    fn key(&self, start: u64, len: u64) -> Option<crate::layer::dedup::KeyToken> {
        self.pieces?.key_source(start, len)
    }

    fn has_key(&self, start: u64, len: u64) -> bool {
        let Some(set) = self.pieces else {
            return false;
        };
        let end = start.saturating_add(len);
        set.pieces.iter().any(|piece| {
            piece.start < end
                && piece.start.saturating_add(piece.len) > start
                && piece.source.key().is_some()
        })
    }

    fn parts(&self, start: u64, len: usize) -> Option<Vec<&'a [u8]>> {
        let set = self.pieces?;
        let end = start.checked_add(len as u64)?;
        let mut parts = Vec::new();
        let mut cursor = start;
        for piece in &set.pieces {
            if piece.start >= end {
                break;
            }
            let piece_end = piece.start.checked_add(piece.len)?;
            if piece_end <= cursor {
                continue;
            }
            if piece.start > cursor {
                return None;
            }
            let overlap_start = cursor.max(piece.start);
            let overlap_end = end.min(piece_end);
            if overlap_start >= overlap_end {
                continue;
            }
            let within = overlap_start - piece.start;
            let take = (overlap_end - overlap_start) as usize;
            match &piece.source {
                PieceSource::Bytes { bytes, offset } => {
                    let at = (*offset + within) as usize;
                    parts.push(bytes.get(at..at + take)?);
                }
                PieceSource::Device { block, offset } => {
                    let prepared = self
                        .prepared
                        .expect("godray dedup run reads a prepared staging block");
                    parts.push(prepared.bytes(*block, *offset + within, take as u64));
                }
                PieceSource::Key { .. } => return None,
            }
            cursor = overlap_end;
            if cursor == end {
                break;
            }
        }
        (cursor == end).then_some(parts)
    }
}

fn dedup_run(
    run: &RunReader<'_>,
    start: u64,
    len: u64,
    planned: &[crate::layer::dedup::KeyToken],
    content: &ContentStream,
    category: godray_format::Category,
    keys: &mut Vec<[u8; 16]>,
    writer: &mut godray_core::binary::Writer,
    claimed: &mut Vec<[u8; 16]>,
) -> Result<(), godray_format::Error> {
    keys.clear();
    let mut zeros = Vec::new();
    let mut position = 0u64;
    let mut window = 0usize;
    while position < len {
        let take = (len - position).min(crate::layer::dedup::DEDUP_BLOCK_BYTES) as usize;
        let source = *planned
            .get(window)
            .expect("godray baseline plan covers every dedup window");
        window += 1;
        if let Some(inherited) = run.key(start + position, take as u64) {
            assert_eq!(
                source, inherited,
                "godray baseline plan agrees with inherited content pieces"
            );
            keys.push(crate::layer::dedup::resolve_key(inherited));
            position += take as u64;
            continue;
        }
        assert!(
            !run.has_key(start + position, take as u64),
            "godray baseline keys must align with the dedup windows they describe"
        );
        let parts = match run.parts(start + position, take) {
            Some(parts) => parts,
            None => {
                zeros.clear();
                zeros.resize(take, 0);
                vec![zeros.as_slice()]
            }
        };
        let mut hasher = xxhash_rust::xxh3::Xxh3::new();
        for part in &parts {
            hasher.update(part);
        }
        let key = hasher.digest128().to_le_bytes();
        crate::layer::dedup::publish_key(source, key);
        if crate::layer::dedup::dedup_table().insert_if_new(&key) {
            claimed.push(key);
            content.push_dedup_run(category, key, &parts)?;
        }
        keys.push(key);
        position += take as u64;
    }
    assert_eq!(
        window,
        len.div_ceil(crate::layer::dedup::DEDUP_BLOCK_BYTES) as usize,
        "godray baseline plan window count matches the run length"
    );
    godray_model::vulkan::manifest::encode_run_keys(writer, keys);
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BaselineTarget {
    Buffer,
    Memory(u64),
    Image((u32, u32, u32, u32)),
}

struct BaselineRun {
    target: BaselineTarget,
    start: u64,
    len: u64,
    keys: Vec<crate::layer::dedup::KeyToken>,
}

fn plan_run(
    pieces: Option<&PieceSet>,
    target: BaselineTarget,
    start: u64,
    key_offset: u64,
    len: u64,
) -> BaselineRun {
    let mut keys =
        Vec::with_capacity(len.div_ceil(crate::layer::dedup::DEDUP_BLOCK_BYTES) as usize);
    let mut position = 0u64;
    while position < len {
        let take = (len - position).min(crate::layer::dedup::DEDUP_BLOCK_BYTES);
        let source = pieces
            .and_then(|set| set.key_source(key_offset + position, take))
            .unwrap_or_else(crate::layer::dedup::allocate_token);
        keys.push(source);
        position += take;
    }
    BaselineRun {
        target,
        start,
        len,
        keys,
    }
}

fn encode_manifest(
    item: &Item,
    prepared: Option<&PreparedRead>,
    content: &ContentStream,
    stage: ContentStage,
    claimed: &mut Vec<[u8; 16]>,
) -> Result<Vec<u8>, godray_format::Error> {
    let category = item.captured.content.category();
    let mut manifest = godray_core::binary::Writer::new();
    stage.encode(&mut manifest);
    godray_model::codec::put_vec(&mut manifest, &item.captured.layouts, |writer, layout| {
        layout.encode(writer);
        Ok(())
    })
    .map_err(crate::layer::state::record_error)?;
    item.captured
        .completeness
        .encode(&mut manifest)
        .map_err(crate::layer::state::record_error)?;
    let mut keys = Vec::new();
    let mut run_index = 0usize;
    match &item.captured.content {
        Content::Buffer { buffer, .. } => {
            manifest.u8(0);
            manifest.u32(buffer.raw());
            let run = RunReader {
                pieces: item.buffer_pieces.as_ref(),
                prepared,
            };
            let len = content_run_len(run.len())?;
            manifest.u32(len);
            let plan = &item.baseline[run_index];
            run_index += 1;
            assert_eq!(plan.target, BaselineTarget::Buffer);
            assert_eq!((plan.start, plan.len), (0, run.len()));
            dedup_run(
                &run,
                0,
                run.len(),
                &plan.keys,
                content,
                category,
                &mut keys,
                &mut manifest,
                claimed,
            )?;
        }
        Content::Image {
            image,
            format,
            extent,
            source_samples,
            samples,
            layers,
        } => {
            manifest.u8(1);
            manifest.u32(image.raw());
            manifest.u32(format.vulkan_code());
            godray_model::codec::put_uints(&mut manifest, extent);
            manifest.u32(*source_samples);
            samples.encode(&mut manifest);
            manifest.count(layers.len())?;
            for (index, layer) in layers.iter().enumerate() {
                let run = RunReader {
                    pieces: item.layers.get(index).and_then(Option::as_ref),
                    prepared,
                };
                let len = content_run_len(run.len())?;
                layer.encode_header(&mut manifest, len);
                let plan = &item.baseline[run_index];
                run_index += 1;
                assert_eq!(
                    plan.target,
                    BaselineTarget::Image((
                        aspect_key(layer.aspect),
                        layer.mip_level,
                        layer.array_layer,
                        layer.sample,
                    ))
                );
                assert_eq!((plan.start, plan.len), (0, run.len()));
                dedup_run(
                    &run,
                    0,
                    run.len(),
                    &plan.keys,
                    content,
                    category,
                    &mut keys,
                    &mut manifest,
                    claimed,
                )?;
            }
        }
        Content::Memory { memory, ranges } => {
            manifest.u8(2);
            manifest.u32(memory.raw());
            manifest.count(ranges.len())?;
            for (index, range) in ranges.iter().enumerate() {
                let run = RunReader {
                    pieces: item.layers.get(index).and_then(Option::as_ref),
                    prepared,
                };
                let len = content_run_len(run.len())?;
                manifest.u64(range.offset);
                manifest.u32(len);
                let plan = &item.baseline[run_index];
                run_index += 1;
                assert_eq!(plan.target, BaselineTarget::Memory(range.offset));
                assert_eq!((plan.start, plan.len), (range.offset, run.len()));
                dedup_run(
                    &run,
                    0,
                    run.len(),
                    &plan.keys,
                    content,
                    category,
                    &mut keys,
                    &mut manifest,
                    claimed,
                )?;
            }
        }
        Content::Alias {
            resource,
            source,
            bytes,
        } => {
            manifest.u8(3);
            manifest.u32(resource.raw());
            source.encode(&mut manifest);
            manifest.u64(*bytes);
        }
        Content::Sparse {
            resource,
            source,
            bytes,
            ranges,
        } => {
            manifest.u8(4);
            manifest.u32(resource.raw());
            source.encode(&mut manifest);
            manifest.u64(*bytes);
            manifest.count(ranges.len())?;
            let run = RunReader {
                pieces: item.buffer_pieces.as_ref(),
                prepared,
            };
            for range in ranges {
                manifest.u64(range.offset);
                manifest.u32(range.len);
                let plan = &item.baseline[run_index];
                run_index += 1;
                assert_eq!(plan.target, BaselineTarget::Buffer);
                assert_eq!((plan.start, plan.len), (range.offset, u64::from(range.len)));
                dedup_run(
                    &run,
                    range.offset,
                    u64::from(range.len),
                    &plan.keys,
                    content,
                    category,
                    &mut keys,
                    &mut manifest,
                    claimed,
                )?;
            }
        }
    }
    assert_eq!(
        run_index,
        item.baseline.len(),
        "godray manifest consumes every planned baseline run"
    );
    Ok(manifest.finish())
}

impl Item {
    pub(crate) fn encode(
        &mut self,
        prepared: Option<&Arc<PreparedRead>>,
        content: Option<&ContentStream>,
        stage: ContentStage,
        frame: u32,
    ) -> Result<u64, godray_format::Error> {
        let mut claimed = Vec::new();
        let outcome = match content {
            Some(content) => self.encode_stream(prepared, content, stage, frame, &mut claimed),
            None => Err(godray_format::Error::ContentSectionMissing),
        };
        match outcome {
            Ok(bytes) => Ok(bytes),
            Err(error) => {
                crate::layer::dirty::clear_full_start();
                for key in claimed {
                    crate::layer::dedup::dedup_table().remove(&key);
                }
                Err(error)
            }
        }
    }

    fn encode_stream(
        &self,
        prepared: Option<&Arc<PreparedRead>>,
        content: &ContentStream,
        stage: ContentStage,
        frame: u32,
        claimed: &mut Vec<[u8; 16]>,
    ) -> Result<u64, godray_format::Error> {
        let bytes = self.byte_len();
        let resource = self.captured.content.resource();
        let category = self.captured.content.category();
        let manifest = encode_manifest(self, prepared.map(Arc::as_ref), content, stage, claimed)?;
        let header = Record::ContentHeader {
            resource,
            stage,
            frame,
        }
        .encode()
        .map_err(crate::layer::state::record_error)?;
        let summary = Record::ContentSummary {
            resource,
            stage,
            frame,
            bytes,
            source_samples: self.captured.content.source_samples(),
            samples: self.captured.content.samples(),
        }
        .encode()
        .map_err(crate::layer::state::record_error)?;
        content.push_group(&[
            (ids::CONTENT_HEADER, category, header),
            (ids::CONTENT_SUMMARY, category, summary),
            (ids::CONTENT, category, manifest),
        ])?;
        Ok(bytes)
    }

    fn finalize_baseline(&mut self, version: u64) {
        self.captured.completeness = self.completeness();
        self.baseline = self.plan_baseline();
        if self.captured.completeness.gaps.is_empty() {
            self.commit_baseline(version);
        } else {
            self.clear_baseline(version);
        }
        self.retain_image_layers(version);
    }

    fn plan_baseline(&self) -> Vec<BaselineRun> {
        let size = |pieces: Option<&PieceSet>| pieces.map_or(0, |set| set.size);
        match &self.captured.content {
            Content::Buffer { .. } => {
                let pieces = self.buffer_pieces.as_ref();
                vec![plan_run(pieces, BaselineTarget::Buffer, 0, 0, size(pieces))]
            }
            Content::Image { layers, .. } => layers
                .iter()
                .enumerate()
                .map(|(index, layer)| {
                    let pieces = self.layers.get(index).and_then(Option::as_ref);
                    plan_run(
                        pieces,
                        BaselineTarget::Image((
                            aspect_key(layer.aspect),
                            layer.mip_level,
                            layer.array_layer,
                            layer.sample,
                        )),
                        0,
                        0,
                        size(pieces),
                    )
                })
                .collect(),
            Content::Memory { ranges, .. } => ranges
                .iter()
                .enumerate()
                .map(|(index, range)| {
                    let pieces = self.layers.get(index).and_then(Option::as_ref);
                    plan_run(
                        pieces,
                        BaselineTarget::Memory(range.offset),
                        range.offset,
                        0,
                        size(pieces),
                    )
                })
                .collect(),
            Content::Sparse { ranges, .. } => ranges
                .iter()
                .map(|range| {
                    plan_run(
                        self.buffer_pieces.as_ref(),
                        BaselineTarget::Buffer,
                        range.offset,
                        range.offset,
                        u64::from(range.len),
                    )
                })
                .collect(),
            Content::Alias { .. } => Vec::new(),
        }
    }

    fn commit_baseline(&self, version: u64) {
        if self.terminal {
            return;
        }
        let id = self.captured.content.resource();
        for run in &self.baseline {
            let expected = run.len.div_ceil(crate::layer::dedup::DEDUP_BLOCK_BYTES);
            assert_eq!(
                run.keys.len() as u64,
                expected,
                "godray content run keys must cover every dedup window"
            );
            for (index, key) in run.keys.iter().enumerate() {
                let relative = index as u64 * crate::layer::dedup::DEDUP_BLOCK_BYTES;
                let len = (run.len - relative).min(crate::layer::dedup::DEDUP_BLOCK_BYTES);
                let start = run.start.saturating_add(relative);
                match run.target {
                    BaselineTarget::Buffer => {
                        crate::layer::dirty::insert_buffer_key(id, start, len, *key, version);
                    }
                    BaselineTarget::Memory(base) => {
                        crate::layer::dirty::insert_memory_key(id, base, start, len, *key, version);
                    }
                    BaselineTarget::Image(layer) => {
                        crate::layer::dirty::insert_image_key(id, layer, start, len, *key, version);
                    }
                }
            }
        }
    }

    fn clear_baseline(&self, version: u64) {
        let id = self.captured.content.resource();
        match &self.captured.content {
            Content::Buffer { .. } | Content::Sparse { .. } => {
                crate::layer::dirty::clear_buffer_baseline(id, version);
            }
            Content::Image { layers, .. } => {
                for layer in layers {
                    crate::layer::dirty::clear_image_layer(
                        id,
                        (
                            aspect_key(layer.aspect),
                            layer.mip_level,
                            layer.array_layer,
                            layer.sample,
                        ),
                        version,
                    );
                }
            }
            Content::Memory { ranges, .. } => {
                for (index, range) in ranges.iter().enumerate() {
                    let size = self
                        .layers
                        .get(index)
                        .and_then(Option::as_ref)
                        .map_or(0, |set| set.size);
                    crate::layer::dirty::clear_memory_baseline(id, range.offset, size, version);
                }
            }
            Content::Alias { .. } => {}
        }
    }

    fn retain_image_layers(&self, version: u64) {
        if self.image_keys.is_empty() {
            return;
        }
        let keys: BTreeSet<(u32, u32, u32, u32)> = self.image_keys.iter().copied().collect();
        crate::layer::dirty::retain_image_layers(self.captured.content.resource(), &keys, version);
    }
}

pub struct Resolved {
    pub sequence: u64,
    pub warnings: Vec<String>,
    pub slots: Vec<SlotId>,
    pub poisoned: Vec<SlotId>,
    pub bytes: u64,
}

fn content_run_len(len: u64) -> Result<u32, godray_format::Error> {
    u32::try_from(len).map_err(|_| godray_format::Error::RecordTooLarge {
        id: ids::CONTENT,
        size: len,
        limit: u64::from(u32::MAX),
    })
}

impl DeviceRead {
    pub fn prepare(self, warnings: &mut Vec<String>) -> Result<PreparedRead, Failure> {
        slot_transition(&self.slot_state, SLOT_READING);
        let device = &*self.ash;
        match unsafe { device.wait_for_fences(&[self.fence], true, FENCE_TIMEOUT_NANOSECONDS) } {
            Ok(()) => {}
            Err(vk::Result::TIMEOUT) => {
                return Err(Failure {
                    message: format!(
                        "content snapshot on vk device 0x{:x} is still executing after {} seconds and was abandoned, so its staging memory stays allocated instead of racing the driver",
                        self.slot.device,
                        FENCE_TIMEOUT_NANOSECONDS / 1_000_000_000
                    ),
                    abandoned: true,
                    slot: self.slot,
                    items: self.items,
                });
            }
            Err(_) => {
                return Err(Failure {
                    message: format!(
                        "content snapshot on vk device 0x{:x} lost its device and was abandoned",
                        self.slot.device
                    ),
                    abandoned: true,
                    slot: self.slot,
                    items: self.items,
                });
            }
        }
        let mut blocks: Vec<MappedBlock> = Vec::with_capacity(self.blocks.len());
        for block in &self.blocks {
            let pointer = match unsafe {
                device.map_memory(block.memory, 0, block.size, vk::MemoryMapFlags::empty())
            } {
                Ok(pointer) => pointer,
                Err(error) => {
                    for mapped in &blocks {
                        unsafe { device.unmap_memory(mapped.memory) };
                    }
                    return Err(Failure {
                        message: format!("content snapshot staging map failed: {error}"),
                        abandoned: false,
                        slot: self.slot,
                        items: self.items,
                    });
                }
            };
            if !block.host_coherent {
                let range = vk::MappedMemoryRange::default()
                    .memory(block.memory)
                    .offset(0)
                    .size(vk::WHOLE_SIZE);
                if let Err(error) = unsafe { device.invalidate_mapped_memory_ranges(&[range]) } {
                    warnings.push(format!(
                        "content snapshot staging invalidate failed: {error}"
                    ));
                }
            }
            blocks.push(MappedBlock {
                memory: block.memory,
                pointer: pointer.cast::<u8>(),
                size: block.size,
            });
        }
        Ok(PreparedRead {
            ash: Arc::clone(&self.ash),
            blocks,
        })
    }
}

impl Snapshot {
    pub fn stage(
        &self,
        pool: &mut Pool,
        mappings: &HashMap<usize, crate::layer::memory::Mapping>,
        stage: ContentStage,
        frame_index: u32,
        version: u64,
        terminal: bool,
        warnings: &mut Vec<String>,
        busy: u64,
    ) -> Staged {
        let mut plan = self.plan();
        let mut aliased: Vec<(ObjectId, u64)> = Vec::new();
        let mut sparse = BTreeSet::new();
        if stage == ContentStage::End {
            plan.buffers.retain_mut(|placement| {
                let id = placement.request.id;
                if crate::layer::dirty::start_captured(id, frame_index) {
                    if crate::layer::dirty::start_reuses(id, frame_index) {
                        aliased.push((id, placement.size));
                        return false;
                    }
                    if placement.route == Route::Device {
                        if let Some(ranges) =
                            crate::layer::dirty::sparse_ranges(id, placement.size, frame_index)
                        {
                            if std::env::var_os("GODRAY_CAPTURE_TRACE").is_some() {
                                let bytes: u64 = ranges.iter().map(|&(_, len)| len).sum();
                                eprintln!(
                                    "w capture sparse buffer #{} ranges {} bytes {}",
                                    id,
                                    ranges.len(),
                                    bytes
                                );
                            }
                            placement.segments = ranges;
                            sparse.insert(id);
                        } else if placement.segments.is_empty() {
                            placement.segments =
                                Placement::<BufferRequest>::full_segments(placement.size);
                        }
                    }
                }
                true
            });
            let mut image_aliases: BTreeMap<ObjectId, u64> = BTreeMap::new();
            plan.images.retain(|placement| {
                let id = placement.request.id;
                if crate::layer::dirty::start_captured(id, frame_index)
                    && crate::layer::dirty::start_reuses(id, frame_index)
                {
                    let bytes = image_aliases.entry(id).or_insert(0);
                    *bytes = bytes.saturating_add(placement.size);
                    return false;
                }
                true
            });
            aliased.extend(image_aliases);
        }
        let tier = Packer::tier(&plan);
        let Plan {
            mut buffers,
            mut images,
            mut memories,
            ..
        } = plan;
        if buffers.is_empty() && images.is_empty() && memories.is_empty() && aliased.is_empty() {
            return Staged::Ready(Pending::new(stage, frame_index, tables().content_stream()));
        }
        let mut items: Vec<Option<Item>> =
            Vec::with_capacity(buffers.len() + images.len() + memories.len() + aliased.len());
        let mut alias_items = Vec::with_capacity(aliased.len());
        for (resource, bytes) in &aliased {
            alias_items.push(items.len());
            items.push(Some(Item {
                captured: Captured {
                    completeness: godray_model::vulkan::Completeness::complete(),
                    content: Content::Alias {
                        resource: *resource,
                        source: ContentStage::Start,
                        bytes: *bytes,
                    },
                    layouts: Vec::new(),
                },
                layers: Vec::new(),
                buffer_pieces: None,
                gaps: Vec::new(),
                terminal,
                image_keys: Vec::new(),
                baseline: Vec::new(),
                claims: Vec::new(),
            }));
        }
        let mut buffer_items = Vec::with_capacity(buffers.len());
        for placement in &buffers {
            buffer_items.push(items.len());
            let content = if sparse.contains(&placement.request.id) {
                Content::Sparse {
                    resource: placement.request.id,
                    source: ContentStage::Start,
                    bytes: placement.size,
                    ranges: placement
                        .segments
                        .iter()
                        .map(|&(offset, len)| SparseRange {
                            offset,
                            len: u32::try_from(len)
                                .expect("godray sparse range fits the capture format"),
                            data: Vec::new(),
                        })
                        .collect(),
                }
            } else {
                Content::Buffer {
                    buffer: placement.request.id,
                    data: Vec::new(),
                }
            };
            items.push(Some(Item {
                captured: Captured {
                    completeness: godray_model::vulkan::Completeness::complete(),
                    content,
                    layouts: Vec::new(),
                },
                layers: Vec::new(),
                buffer_pieces: None,
                gaps: Vec::new(),
                terminal,
                image_keys: Vec::new(),
                baseline: Vec::new(),
                claims: Vec::new(),
            }));
        }
        let mut memory_items: Vec<(ObjectId, usize)> = Vec::new();
        for request in &self.memories {
            let first = items.len();
            items.push(Some(Item {
                captured: Captured {
                    completeness: godray_model::vulkan::Completeness::complete(),
                    content: Content::Memory {
                        memory: request.id,
                        ranges: request
                            .ranges
                            .iter()
                            .map(
                                |&(range_offset, _)| godray_model::vulkan::MemoryContentRange {
                                    offset: range_offset,
                                    data: Vec::new(),
                                },
                            )
                            .collect(),
                    },
                    layouts: Vec::new(),
                },
                layers: vec![None; request.ranges.len()],
                buffer_pieces: None,
                gaps: Vec::new(),
                terminal,
                image_keys: Vec::new(),
                baseline: Vec::new(),
                claims: Vec::new(),
            }));
            memory_items.push((request.id, first));
        }
        let device = &*self.ash;
        let mut packer = Packer {
            blocks: Vec::new(),
            capacity: tier,
        };
        packer.assign(
            buffers
                .iter_mut()
                .filter(|placement| placement.route == Route::Device),
        );
        packer.assign(
            memories
                .iter_mut()
                .filter(|placement| placement.route == Route::Device),
        );
        packer.assign(
            images
                .iter_mut()
                .filter(|placement| placement.route == Route::Device),
        );
        let blocks = packer.blocks.clone();
        let sizes: Vec<u64> = blocks.iter().map(|block| block.capacity).collect();
        let has_device_content = !sizes.is_empty();
        let required = sizes
            .iter()
            .fold(0u64, |total, size| total.saturating_add(*size));
        let mut index = None;
        if has_device_content {
            if !pool.has_suitable(&sizes) {
                if busy > 0 && busy.saturating_add(required) > STAGING_BUDGET_BYTES {
                    return Staged::Deferred;
                }
                self.trim_pool(pool, required);
            }
            index = match pool.claim(&sizes) {
                Some(claimed) => Some(claimed),
                None => self.create_slot(pool, &sizes, warnings),
            };
            if index.is_none() {
                return Staged::Ready(Pending::new(stage, frame_index, tables().content_stream()));
            }
        }
        let groups = group_images(&images);
        let mut extractable: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut group_gaps: BTreeMap<ObjectId, godray_model::vulkan::ContentGap> = BTreeMap::new();
        for (id, group) in &groups {
            if group.request.samples <= 1 || !group.has_device() {
                continue;
            }
            let packing_ok = group.placements.iter().all(|placement| {
                godray_multisample::SamplePacking::of(
                    placement.request.format,
                    placement.request.aspect,
                )
                .is_some()
            });
            let color_placements = group
                .placements
                .iter()
                .any(|placement| placement.request.aspect == ImageAspect::Color);
            let usage_ok = group.request.sampled && (!color_placements || group.request.mutable);
            let supported = packing_ok && usage_ok;
            extractable.insert(*id, supported);
            if !supported {
                if !packing_ok {
                    warnings.push(format!(
                        "image #{id} is multisampled with {samples} samples and its format is not extractable sample by sample, so its content was not captured",
                        samples = group.request.samples
                    ));
                    group_gaps.insert(*id, godray_model::vulkan::ContentGap::UnpackableSamples);
                } else if !group.request.sampled {
                    warnings.push(format!(
                        "image #{id} is multisampled with {samples} samples and was created before capture without sampled usage, so its content was not captured",
                        samples = group.request.samples
                    ));
                    group_gaps.insert(*id, godray_model::vulkan::ContentGap::UnsampledMsaa);
                } else {
                    warnings.push(format!(
                        "image #{id} is multisampled with {samples} samples and was created before capture without mutable format, so its color content was not captured",
                        samples = group.request.samples
                    ));
                    group_gaps.insert(*id, godray_model::vulkan::ContentGap::UnmutableMsaa);
                }
            }
        }
        let mut group_items: BTreeMap<ObjectId, (usize, &ImageGroup<'_>)> = BTreeMap::new();
        for (id, group) in &groups {
            let first = items.len();
            let mut layers = Vec::with_capacity(group.placements.len());
            for placement in &group.placements {
                let geometry = placement
                    .request
                    .layout
                    .geometry(group.request.extent, placement.mip_level);
                layers.push(ContentLayer {
                    mip_level: placement.mip_level,
                    array_layer: placement.array_layer,
                    sample: placement.sample,
                    aspect: placement.request.aspect,
                    row_pitch: geometry.row_bytes,
                    data: Vec::new(),
                });
            }
            let samples = if group.request.samples <= 1 {
                ContentSamples::Single
            } else {
                ContentSamples::Sampled {
                    samples: group.request.samples,
                }
            };
            let mut gaps = Vec::new();
            if let Some(gap) = group_gaps.get(id) {
                gaps.push(*gap);
            }
            if group.request.host_unreachable {
                gaps.push(godray_model::vulkan::ContentGap::HostUnreachable);
            }
            items.push(Some(Item {
                captured: Captured {
                    completeness: godray_model::vulkan::Completeness::complete(),
                    content: Content::Image {
                        image: *id,
                        format: group.request.format,
                        extent: group.request.extent,
                        source_samples: group.request.samples,
                        samples,
                        layers,
                    },
                    layouts: group.contents(),
                },
                layers: vec![None; group.placements.len()],
                buffer_pieces: None,
                gaps,
                terminal,
                image_keys: group
                    .placements
                    .iter()
                    .map(|placement| {
                        (
                            aspect_key(placement.request.aspect),
                            placement.mip_level,
                            placement.array_layer,
                            placement.sample,
                        )
                    })
                    .collect(),
                baseline: Vec::new(),
                claims: Vec::new(),
            }));
            group_items.insert(*id, (first, group));
        }
        let needs_extraction = group_items.values().any(|(_, group)| {
            group.request.samples > 1
                && group.has_device()
                && extractable.get(&group.request.id).copied().unwrap_or(false)
        });
        let extractor_created = if needs_extraction {
            pool.extractor(device).is_some()
        } else {
            false
        };
        if needs_extraction && !extractor_created {
            warnings.push(format!(
                "multisample extraction pipelines could not be created on vk device 0x{:x}, so multisampled content was not captured",
                self.device.as_raw()
            ));
            for (id, (first, group)) in &group_items {
                let extractable_msaa = group.request.samples > 1
                    && group.has_device()
                    && extractable.get(id).copied().unwrap_or(false);
                if extractable_msaa && let Some(Some(item)) = items.get_mut(*first) {
                    item.push_gap(godray_model::vulkan::ContentGap::ExtractorUnavailable);
                }
            }
        }
        let needs_sampling = group_items
            .values()
            .any(|(_, group)| group.request.sampled_migration.is_some() && group.has_device());
        let sampled_created = if needs_sampling {
            pool.sampled_extractor(device).is_some()
        } else {
            false
        };
        if needs_sampling && !sampled_created {
            warnings.push(format!(
                "external format sampling migration pipelines could not be created on vk device 0x{:x}, so external format content was not captured",
                self.device.as_raw()
            ));
            for (first, group) in group_items.values() {
                if group.request.sampled_migration.is_some()
                    && group.has_device()
                    && let Some(Some(item)) = items.get_mut(*first)
                {
                    item.push_gap(godray_model::vulkan::ContentGap::ExtractorUnavailable);
                }
            }
        }
        let full_start_candidates: Vec<(usize, ObjectId, u64, u64, bool)> =
            if stage == ContentStage::Start {
                let mut candidates = Vec::new();
                for (position, placement) in buffers.iter().enumerate() {
                    let id = placement.request.id;
                    let full = placement.size > 0
                        && placement.segments.len() == 1
                        && placement.segments[0] == (0, placement.size);
                    if !full {
                        continue;
                    }
                    let item_index = buffer_items[position];
                    let Some(Some(item)) = items.get(item_index) else {
                        continue;
                    };
                    if !matches!(item.captured.content, Content::Buffer { .. }) {
                        continue;
                    }
                    candidates.push((
                        item_index,
                        id,
                        placement.size,
                        crate::layer::dirty::generation(id),
                        placement.route == Route::Device,
                    ));
                }
                for (id, (first, group)) in &group_items {
                    let full = !group.placements.is_empty()
                        && group.placements.iter().all(|placement| {
                            placement.size > 0
                                && placement.segments.len() == 1
                                && placement.segments[0] == (0, placement.size)
                        });
                    if !full {
                        continue;
                    }
                    let Some(Some(item)) = items.get(*first) else {
                        continue;
                    };
                    if !matches!(item.captured.content, Content::Image { .. }) {
                        continue;
                    }
                    let bytes = group
                        .placements
                        .iter()
                        .map(|placement| placement.size)
                        .fold(0u64, u64::saturating_add);
                    candidates.push((
                        *first,
                        *id,
                        bytes,
                        crate::layer::dirty::generation(*id),
                        false,
                    ));
                }
                candidates
            } else {
                Vec::new()
            };
        let recorded = index.map(|index| {
            let extractor = if needs_extraction {
                pool.extractor
                    .as_ref()
                    .and_then(|entry| entry.as_ref().ok())
            } else {
                None
            };
            let sampled = if needs_sampling {
                pool.sampled_extractor
                    .as_ref()
                    .and_then(|entry| entry.as_ref().ok())
            } else {
                None
            };
            self.record_device(
                device,
                extractor,
                sampled,
                &mut pool.slots[index],
                &buffers,
                &memories,
                &group_items,
                &extractable,
                warnings,
            )
        });
        let recorded = recorded.flatten();
        for placement in &memories {
            if placement.route != Route::Device {
                continue;
            }
            let recorded_chunk = recorded.as_ref().is_some_and(|recorded| {
                recorded
                    .memories
                    .contains(&(placement.request.id, placement.request.index))
            });
            let Some((_, first)) = memory_items
                .iter()
                .find(|(id, _)| *id == placement.request.id)
            else {
                continue;
            };
            let Some(Some(item)) = items.get_mut(*first) else {
                continue;
            };
            if !recorded_chunk && !placement.segments.is_empty() {
                item.push_gap(godray_model::vulkan::ContentGap::AliasFailed);
                continue;
            }
            let range_offset = placement.request.range_offset;
            let memory_id = placement.request.id;
            let block = placement.block;
            let block_offset = placement.block_offset;
            let set = compose_pieces(
                placement.size,
                &placement.segments,
                move |start, _len| PieceSource::Device {
                    block,
                    offset: block_offset + start,
                },
                |start, len| {
                    crate::layer::dirty::baseline_memory_keys(
                        memory_id,
                        range_offset,
                        range_offset + start,
                        range_offset + start + len,
                    )
                },
            );
            if let Some(layer) = item.layers.get_mut(placement.request.index) {
                *layer = Some(set);
            }
        }
        if let Some(recorded) = &recorded {
            for (gap_id, gap) in &recorded.extraction_gaps {
                let Some((first, _)) = group_items.get(gap_id) else {
                    continue;
                };
                if let Some(Some(item)) = items.get_mut(*first) {
                    item.push_gap(*gap);
                }
            }
        }
        for (id, (first, group)) in &group_items {
            let positions = recorded
                .as_ref()
                .and_then(|recorded| recorded.positions.get(id));
            for (position, placement) in group.placements.iter().enumerate() {
                if placement.route != Route::Device {
                    continue;
                }
                let Some(Some(item)) = items.get_mut(*first) else {
                    continue;
                };
                let key = (
                    aspect_key(placement.request.aspect),
                    placement.mip_level,
                    placement.array_layer,
                    placement.sample,
                );
                if placement.segments.is_empty() {
                    let anchor =
                        crate::layer::dirty::baseline_image_layer(placement.request.id, key)
                            .expect(
                                "godray inherit copy plan implies a baseline image layer exists",
                            );
                    if let Some(layer) = item.layers.get_mut(position) {
                        *layer = Some(PieceSet::keys(placement.size, &anchor));
                    }
                    continue;
                }
                if !positions.is_some_and(|recorded| recorded.contains(&position)) {
                    continue;
                }
                if let Some(layer) = item.layers.get_mut(position) {
                    *layer = Some(PieceSet::device(
                        placement.size,
                        placement.block,
                        placement.block_offset,
                    ));
                }
            }
        }
        let mut reads = Vec::new();
        {
            for (position, placement) in buffers.iter().enumerate() {
                if placement.route == Route::Host {
                    continue;
                }
                let Some(Some(item)) = items.get_mut(buffer_items[position]) else {
                    continue;
                };
                let size = placement.size;
                if placement.segments.is_empty() {
                    if size == 0 {
                        item.buffer_pieces = Some(PieceSet {
                            size: 0,
                            pieces: Vec::new(),
                        });
                        continue;
                    }
                    let anchor =
                        crate::layer::dirty::baseline_buffer_keys(placement.request.id, 0, size);
                    assert!(
                        anchor.iter().map(|span| span.len).sum::<u64>() == size,
                        "godray inherit copy plan implies full baseline buffer coverage"
                    );
                    item.buffer_pieces = Some(PieceSet::keys(size, &anchor));
                    continue;
                }
                if recorded.is_none() {
                    continue;
                }
                let buffer_id = placement.request.id;
                let block = placement.block;
                let block_offset = placement.block_offset;
                let sparse_item = matches!(&item.captured.content, Content::Sparse { .. });
                let set = if sparse_item {
                    compose_sparse_pieces(size, &placement.segments, move |start, _len| {
                        PieceSource::Device {
                            block,
                            offset: block_offset + start,
                        }
                    })
                } else {
                    compose_pieces(
                        size,
                        &placement.segments,
                        move |start, _len| PieceSource::Device {
                            block,
                            offset: block_offset + start,
                        },
                        move |start, len| {
                            crate::layer::dirty::baseline_buffer_keys(buffer_id, start, start + len)
                        },
                    )
                };
                item.buffer_pieces = Some(set);
            }
        }
        if let (Some(index), true) = (index, recorded.is_some()) {
            let slot = SlotId {
                device: self.device.as_raw() as usize,
                family: self.family,
                index,
            };
            let commands = pool.slots[index]
                .commands
                .as_ref()
                .expect("godray readback slot keeps its command resources");
            reads.push(DeviceRead {
                ash: Arc::clone(&self.ash),
                fence: commands.fence,
                blocks: pool.slots[index]
                    .stagings
                    .iter()
                    .map(|staging| BlockView {
                        memory: staging.memory,
                        size: staging.size,
                        host_coherent: staging.host_coherent,
                    })
                    .collect(),
                items: Vec::new(),
                slot,
                slot_state: Arc::clone(&pool.slots[index].state),
                queue: self.queue,
                control: Arc::new(crate::layer::executor::ReadControl::new(
                    self.queue.as_raw() as usize,
                )),
            });
            slot_transition(&pool.slots[index].state, SLOT_GPU_IN_FLIGHT);
        } else if let Some(index) = index {
            pool.release(index);
        }
        self.host_written_content(
            device,
            mappings,
            &buffers,
            &memories,
            &memory_items,
            &buffer_items,
            &mut items,
            warnings,
        );
        self.host_content(device, mappings, &group_items, &mut items, warnings);
        let mut memories_referenced: BTreeSet<ObjectId> = BTreeSet::new();
        for placement in &memories {
            if placement.route == Route::Device {
                memories_referenced.insert(placement.request.id);
            }
        }
        let mut hosts = Vec::new();
        let all_items: Vec<usize> = alias_items
            .iter()
            .copied()
            .chain(buffer_items.iter().copied())
            .chain(memory_items.iter().map(|(_, first)| *first))
            .chain(group_items.values().map(|(first, _)| *first))
            .collect();
        for index in all_items {
            let needs_prepare = items
                .get(index)
                .and_then(|item| item.as_ref())
                .is_some_and(Item::has_device_content);
            if needs_prepare {
                if let Some(read) = reads.last_mut() {
                    read.items.push(index);
                } else {
                    hosts.push(index);
                }
            } else {
                hosts.push(index);
            }
        }
        let mut device_resources: BTreeSet<ObjectId> = buffers
            .iter()
            .filter(|placement| placement.route == Route::Device)
            .map(|placement| placement.request.id)
            .collect();
        device_resources.extend(memories.iter().filter_map(|placement| {
            (placement.route == Route::Device).then_some(placement.request.id)
        }));
        for (id, (_, group)) in &group_items {
            if group
                .placements
                .iter()
                .any(|placement| placement.route == Route::Device)
            {
                device_resources.insert(*id);
            }
        }
        if stage == ContentStage::End {
            let copy_ok = recorded.is_some() || !has_device_content;
            for (position, placement) in buffers.iter().enumerate() {
                if placement.segments.is_empty() {
                    continue;
                }
                if placement.route == Route::Device && !copy_ok {
                    continue;
                }
                let Some(Some(item)) = items.get_mut(buffer_items[position]) else {
                    continue;
                };
                let ranges: Vec<(u64, u64)> = placement
                    .segments
                    .iter()
                    .map(|&(start, length)| (start, start.saturating_add(length)))
                    .collect();
                let claim = crate::layer::dirty::claim_memory_ranges(placement.request.id, &ranges);
                item.claims.push(claim);
                if let Some((memory, offset, _)) =
                    crate::layer::state::binding_of(placement.request.id)
                {
                    let absolute: Vec<(u64, u64)> = ranges
                        .iter()
                        .map(|&(start, end)| {
                            (offset.saturating_add(start), offset.saturating_add(end))
                        })
                        .collect();
                    let claim = crate::layer::dirty::claim_memory_ranges(memory, &absolute);
                    item.claims.push(claim);
                }
            }
            {
                let mut copied_cells: BTreeMap<ObjectId, BTreeSet<(u32, u32, u32)>> =
                    BTreeMap::new();
                let mut covered_images: BTreeSet<ObjectId> = BTreeSet::new();
                for placement in &images {
                    if placement.route != Route::Device {
                        continue;
                    }
                    if copy_ok {
                        covered_images.insert(placement.request.id);
                        if placement.segments.is_empty() {
                            continue;
                        }
                        copied_cells
                            .entry(placement.request.id)
                            .or_default()
                            .insert((
                                aspect_key(placement.request.aspect),
                                placement.mip_level,
                                placement.array_layer,
                            ));
                    }
                }
                for (id, cells) in copied_cells {
                    let claim = crate::layer::dirty::claim_image_copy(
                        id,
                        &cells,
                        covered_images.contains(&id),
                    );
                    if let Some((first, _)) = group_items.get(&id)
                        && let Some(Some(item)) = items.get_mut(*first)
                    {
                        item.claims.push(claim);
                    } else {
                        claim.commit();
                    }
                }
            }
            for placement in &memories {
                if placement.segments.is_empty() {
                    continue;
                }
                if placement.route == Route::Device && !copy_ok {
                    continue;
                }
                let ranges: Vec<(u64, u64)> = placement
                    .segments
                    .iter()
                    .map(|&(start, length)| {
                        let first = placement.request.range_offset.saturating_add(start);
                        (first, first.saturating_add(length))
                    })
                    .collect();
                let claim = crate::layer::dirty::claim_memory_ranges(placement.request.id, &ranges);
                crate::layer::dirty::trim_memory_baseline(placement.request.id, &ranges);
                let item_index = memory_items
                    .iter()
                    .find(|(id, _)| *id == placement.request.id)
                    .map(|(_, first)| *first);
                match item_index
                    .and_then(|first| items.get_mut(first))
                    .and_then(Option::as_mut)
                {
                    Some(item) => item.claims.push(claim),
                    None => claim.commit(),
                }
            }
        }
        if stage == ContentStage::Start && (index.is_none() || recorded.is_some()) {
            for (item_index, resource, bytes, generation, device_buffer) in full_start_candidates {
                if crate::layer::dirty::generation(resource) != generation {
                    continue;
                }
                let complete = items
                    .get(item_index)
                    .and_then(Option::as_ref)
                    .is_some_and(|item| item.gaps.is_empty() && item.structurally_complete());
                if !complete {
                    continue;
                }
                crate::layer::dirty::mark_full_start(frame_index, resource, generation, bytes);
                if device_buffer {
                    crate::layer::dirty::consume_buffer(resource, bytes);
                }
            }
        }
        for item in items.iter_mut().flatten() {
            item.finalize_baseline(version);
        }
        Staged::Ready(Pending {
            sequence: 0,
            stage,
            frame_index,
            content: tables().content_stream(),
            warnings: Vec::new(),
            device_resources,
            memories: memories_referenced,
            items,
            hosts,
            reads,
            relay_replacements: recorded
                .as_ref()
                .map(|recorded| recorded.relay.clone())
                .unwrap_or_default(),
        })
    }

    fn trim_pool(&self, pool: &mut Pool, required: u64) {
        let total = pool.total_bytes();
        let excess = total
            .saturating_add(required)
            .saturating_sub(STAGING_BUDGET_BYTES);
        if excess == 0 {
            return;
        }
        for slot in pool.take_evictable(excess) {
            self.destroy_slot(slot);
        }
    }

    fn destroy_slot(&self, slot: Slot) {
        for staging in slot.stagings {
            unsafe {
                self.ash.destroy_buffer(staging.buffer, None);
                self.ash.free_memory(staging.memory, None);
            }
        }
        for view in slot.pending_views {
            unsafe { self.ash.destroy_image_view(view, None) };
        }
        for buffer in slot.pending_buffers {
            unsafe { self.ash.destroy_buffer(buffer, None) };
        }
        for sampler in slot.pending_samplers {
            unsafe { self.ash.destroy_sampler(sampler, None) };
        }
        for conversion in slot.pending_conversions {
            unsafe { self.ash.destroy_sampler_ycbcr_conversion(conversion, None) };
        }
        if let Some(commands) = slot.commands {
            unsafe {
                self.ash.destroy_fence(commands.fence, None);
                self.ash.destroy_descriptor_pool(commands.descriptors, None);
                self.ash.destroy_command_pool(commands.pool, None);
            }
        }
    }

    fn create_slot(
        &self,
        pool: &mut Pool,
        sizes: &[u64],
        warnings: &mut Vec<String>,
    ) -> Option<usize> {
        let device = &*self.ash;
        let mut stagings = Vec::with_capacity(sizes.len());
        for size in sizes {
            match Staging::create(device, self, *size, warnings) {
                Some(staging) => stagings.push(staging),
                None => {
                    for staging in stagings {
                        unsafe {
                            device.destroy_buffer(staging.buffer, None);
                            device.free_memory(staging.memory, None);
                        }
                    }
                    return None;
                }
            }
        }
        let commands = match self.create_commands(device, warnings) {
            Some(commands) => commands,
            None => {
                for staging in stagings {
                    unsafe {
                        device.destroy_buffer(staging.buffer, None);
                        device.free_memory(staging.memory, None);
                    }
                }
                return None;
            }
        };
        let index = pool.slots.len();
        pool.slots.push(Slot {
            stagings,
            commands: Some(commands),
            pending_views: Vec::new(),
            pending_buffers: Vec::new(),
            pending_samplers: Vec::new(),
            pending_conversions: Vec::new(),
            state: Arc::new(std::sync::atomic::AtomicU8::new(SLOT_RECORDING)),
            poisoned: false,
        });
        Some(index)
    }

    fn create_commands(
        &self,
        device: &ash::Device,
        warnings: &mut Vec<String>,
    ) -> Option<CommandSlot> {
        let pool_info = vk::CommandPoolCreateInfo::default()
            .queue_family_index(self.family)
            .flags(vk::CommandPoolCreateFlags::TRANSIENT);
        let pool = match unsafe { device.create_command_pool(&pool_info, None) } {
            Ok(pool) => pool,
            Err(error) => {
                warnings.push(format!("content snapshot command pool failed: {error}"));
                return None;
            }
        };
        let allocate_info = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        let buffers = match unsafe { device.allocate_command_buffers(&allocate_info) } {
            Ok(buffers) => buffers,
            Err(error) => {
                warnings.push(format!("content snapshot command buffer failed: {error}"));
                unsafe { device.destroy_command_pool(pool, None) };
                return None;
            }
        };
        let fence = match unsafe { device.create_fence(&vk::FenceCreateInfo::default(), None) } {
            Ok(fence) => fence,
            Err(error) => {
                warnings.push(format!("content snapshot fence failed: {error}"));
                unsafe {
                    device.free_command_buffers(pool, &buffers);
                    device.destroy_command_pool(pool, None);
                }
                return None;
            }
        };
        let pool_sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLED_IMAGE,
                descriptor_count: 256,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_BUFFER,
                descriptor_count: 256,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLER,
                descriptor_count: 256,
            },
        ];
        let descriptor_info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(128)
            .pool_sizes(&pool_sizes);
        let descriptors = match unsafe { device.create_descriptor_pool(&descriptor_info, None) } {
            Ok(descriptors) => descriptors,
            Err(error) => {
                warnings.push(format!("content snapshot descriptor pool failed: {error}"));
                unsafe {
                    device.destroy_fence(fence, None);
                    device.free_command_buffers(pool, &buffers);
                    device.destroy_command_pool(pool, None);
                }
                return None;
            }
        };
        Some(CommandSlot {
            pool,
            buffer: buffers[0],
            fence,
            descriptors,
        })
    }

    fn plan(&self) -> Plan {
        let mut total = 0u64;
        let mut buffers = Vec::with_capacity(self.buffers.len());
        for request in &self.buffers {
            let size = request.size;
            let route = if request.host_read.is_some() {
                Route::Host
            } else {
                Route::Device
            };
            let segments = match crate::layer::dirty::clip_ranges(request.id, 0, size) {
                crate::layer::dirty::Clip::Skip => Vec::new(),
                crate::layer::dirty::Clip::Full => Placement::<BufferRequest>::full_segments(size),
                crate::layer::dirty::Clip::Partial(segments) => segments,
            };
            if route == Route::Device {
                total = align(total + size);
            }
            buffers.push(Placement {
                request: *request,
                route,
                mip_level: 0,
                array_layer: 0,
                sample: 0,
                size,
                block: 0,
                block_offset: 0,
                segments,
            });
        }
        let mut memories = Vec::new();
        for request in &self.memories {
            for (index, &(range_offset, size)) in request.ranges.iter().enumerate() {
                let end = range_offset.saturating_add(size);
                let host_written = crate::layer::state::tables()
                    .host_write_ranges_read()
                    .intersects(request.id, range_offset, end);
                let device_written =
                    crate::layer::writerproof::write_overlaps(request.id, range_offset, end)
                        .iter()
                        .any(|(_, _, writer)| {
                            *writer != crate::layer::writerproof::OverlapWriter::Host
                        });
                let route = if host_written && !device_written {
                    Route::Host
                } else {
                    Route::Device
                };
                let segments =
                    match crate::layer::dirty::clip_memory(request.id, range_offset, size) {
                        crate::layer::dirty::Clip::Skip => Vec::new(),
                        crate::layer::dirty::Clip::Full => {
                            Placement::<MemoryChunk>::full_segments(size)
                        }
                        crate::layer::dirty::Clip::Partial(segments) => segments
                            .iter()
                            .map(|&(start, length)| (start - range_offset, length))
                            .collect(),
                    };
                if route == Route::Device {
                    total = align(total + size);
                }
                memories.push(Placement {
                    request: MemoryChunk {
                        id: request.id,
                        memory: request.memory,
                        range_offset,
                        index,
                    },
                    route,
                    mip_level: 0,
                    array_layer: 0,
                    sample: 0,
                    size,
                    block: 0,
                    block_offset: 0,
                    segments,
                });
            }
        }
        let mut images = Vec::new();
        for request in &self.images {
            let routes = [
                (Route::Device, request.device.as_slice()),
                (Route::Host, request.host.as_slice()),
            ];
            let samples = if request.samples > 1 {
                request.samples
            } else {
                1
            };
            for (route, layouts) in routes {
                for layout in layouts {
                    let mip_end = resolve_count(
                        layout.range.base_mip_level,
                        layout.range.level_count,
                        request.mip_levels,
                        REMAINING_MIP_LEVELS,
                    );
                    let layer_end = resolve_count(
                        layout.range.base_array_layer,
                        layout.range.layer_count,
                        request.array_layers,
                        REMAINING_ARRAY_LAYERS,
                    );
                    for mip_level in layout.range.base_mip_level..mip_end {
                        let size = if request.samples > 1 {
                            let extent =
                                request.layout.pixel_level_extent(request.extent, mip_level);
                            match godray_multisample::SamplePacking::of(
                                request.format,
                                request.aspect,
                            ) {
                                Some(packing) => packing.padded_plane_bytes(extent[0], extent[1]),
                                None => request.layout.size_of_extent(extent, 1, 1),
                            }
                        } else {
                            request.layout.geometry(request.extent, mip_level).bytes()
                        };
                        for array_layer in layout.range.base_array_layer..layer_end {
                            for sample in 0..samples {
                                if route == Route::Device {
                                    total = align(total + size);
                                }
                                images.push(Placement {
                                    request: request.clone(),
                                    route,
                                    mip_level,
                                    array_layer,
                                    sample,
                                    size,
                                    block: 0,
                                    block_offset: 0,
                                    segments: Placement::<ImageRequest>::full_segments(size),
                                });
                            }
                        }
                    }
                }
            }
        }
        for placement in &mut images {
            if placement.route != Route::Device {
                continue;
            }
            let id = placement.request.id;
            let key = (
                aspect_key(placement.request.aspect),
                placement.mip_level,
                placement.array_layer,
                placement.sample,
            );
            let covered = crate::layer::dirty::baseline_covers_image_layer(id, key);
            if !covered {
                continue;
            }
            if crate::layer::dirty::image_cell_dirty(
                id,
                key.0,
                placement.mip_level,
                placement.array_layer,
            ) {
                continue;
            }
            placement.segments.clear();
        }
        Plan {
            buffers,
            images,
            memories,
            total,
        }
    }

    fn record_device(
        &self,
        device: &ash::Device,
        extractor: Option<&godray_multisample::Extractor>,
        sampled_extractor: Option<&godray_multisample::SampledExtractor>,
        slot: &mut Slot,
        buffers: &[Placement<BufferRequest>],
        memories: &[Placement<MemoryChunk>],
        groups: &BTreeMap<ObjectId, (usize, &ImageGroup<'_>)>,
        extractable: &BTreeMap<ObjectId, bool>,
        warnings: &mut Vec<String>,
    ) -> Option<Recorded> {
        let commands = slot
            .commands
            .as_ref()
            .expect("godray readback slot keeps its command resources");
        let pool = commands.pool;
        let command_buffer = commands.buffer;
        let fence = commands.fence;
        let descriptors = commands.descriptors;
        if unsafe { device.reset_command_pool(pool, vk::CommandPoolResetFlags::empty()) }.is_err() {
            warnings.push("content snapshot command pool could not be reset".to_owned());
            return None;
        }
        if unsafe {
            device.reset_descriptor_pool(descriptors, vk::DescriptorPoolResetFlags::empty())
        }
        .is_err()
        {
            warnings.push("content snapshot descriptor pool could not be reset".to_owned());
            return None;
        }
        for view in std::mem::take(&mut slot.pending_views) {
            unsafe { device.destroy_image_view(view, None) };
        }
        for buffer in std::mem::take(&mut slot.pending_buffers) {
            unsafe { device.destroy_buffer(buffer, None) };
        }
        for sampler in std::mem::take(&mut slot.pending_samplers) {
            unsafe { device.destroy_sampler(sampler, None) };
        }
        for conversion in std::mem::take(&mut slot.pending_conversions) {
            unsafe { device.destroy_sampler_ycbcr_conversion(conversion, None) };
        }
        Self::adopt_dispatch(self.device, command_buffer);
        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        if unsafe { device.begin_command_buffer(command_buffer, &begin) }.is_err() {
            warnings.push("content snapshot command buffer could not be recorded".to_owned());
            return None;
        }
        Self::record_availability(device, command_buffer);
        let mut buffer_copied = 0u64;
        let mut buffer_full = 0u64;
        let mut memory_copied = 0u64;
        let mut memory_full = 0u64;
        for placement in buffers {
            if placement.route == Route::Host {
                continue;
            }
            buffer_full = buffer_full.saturating_add(placement.size);
            let segments = placement
                .segments
                .iter()
                .map(|&(_, length)| length)
                .sum::<u64>();
            buffer_copied = buffer_copied.saturating_add(segments);
            for &(start, length) in &placement.segments {
                let region = vk::BufferCopy::default()
                    .src_offset(start)
                    .dst_offset(placement.block_offset + start)
                    .size(length);
                unsafe {
                    device.cmd_copy_buffer(
                        command_buffer,
                        placement.request.buffer,
                        slot.stagings[placement.block].buffer,
                        &[region],
                    )
                };
            }
        }
        let mut extraction_gaps: Vec<(ObjectId, godray_model::vulkan::ContentGap)> = Vec::new();
        let mut memory_positions: BTreeSet<(ObjectId, usize)> = BTreeSet::new();
        for placement in memories {
            if placement.route == Route::Host {
                memory_positions.insert((placement.request.id, placement.request.index));
                continue;
            }
            if placement.segments.is_empty() {
                memory_positions.insert((placement.request.id, placement.request.index));
                memory_full = memory_full.saturating_add(placement.size);
                continue;
            }
            memory_full = memory_full.saturating_add(placement.size);
            let segments = placement
                .segments
                .iter()
                .map(|&(_, length)| length)
                .sum::<u64>();
            memory_copied = memory_copied.saturating_add(segments);
            let Some((alias, head)) = self.alias_buffer(
                device,
                placement.request.memory,
                placement.request.range_offset,
                placement.size,
                slot,
                warnings,
            ) else {
                continue;
            };
            for &(start, length) in &placement.segments {
                let region = vk::BufferCopy::default()
                    .src_offset(head + start)
                    .dst_offset(placement.block_offset + start)
                    .size(length);
                unsafe {
                    device.cmd_copy_buffer(
                        command_buffer,
                        alias,
                        slot.stagings[placement.block].buffer,
                        &[region],
                    )
                };
            }
            memory_positions.insert((placement.request.id, placement.request.index));
        }
        let mut recorded: BTreeMap<ObjectId, BTreeSet<usize>> = BTreeMap::new();
        for (id, (_, group)) in groups {
            if !group.has_device() {
                continue;
            }
            let positions = if let Some(external_format) = group.request.sampled_migration {
                if let Some(sampler) = sampled_extractor {
                    let (positions, mut gaps) = self.record_sampled_migration(
                        device,
                        sampler,
                        command_buffer,
                        slot,
                        group,
                        external_format,
                        warnings,
                    );
                    extraction_gaps.append(&mut gaps);
                    positions
                } else {
                    BTreeSet::new()
                }
            } else if group.request.samples <= 1 {
                self.record_single_sample(device, command_buffer, slot, group);
                Self::device_positions(group).collect()
            } else if extractable.get(id).copied().unwrap_or(false) {
                if let Some(extractor) = extractor {
                    let (positions, mut gaps) = self.record_extraction(
                        device,
                        extractor,
                        command_buffer,
                        slot,
                        group,
                        warnings,
                    );
                    extraction_gaps.append(&mut gaps);
                    positions
                } else {
                    BTreeSet::new()
                }
            } else {
                BTreeSet::new()
            };
            recorded.insert(*id, positions);
        }
        Self::record_host_read_barrier(device, command_buffer);
        if unsafe { device.end_command_buffer(command_buffer) }.is_err() {
            warnings.push("content snapshot command buffer could not be recorded".to_owned());
            return None;
        }
        let mut relay = Vec::new();
        let mut waits = Vec::new();
        let mut signals = Vec::new();
        for (_, group) in groups.values() {
            let Some(acquire) = group.request.relay_acquire else {
                continue;
            };
            let copied = recorded
                .get(&group.request.id)
                .is_some_and(|positions| !positions.is_empty());
            if !copied {
                continue;
            }
            if relay
                .iter()
                .any(|entry: &crate::layer::timelines::SemaphoreReplacement| {
                    entry.canonical == acquire.canonical
                })
            {
                continue;
            }
            match unsafe { device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) } {
                Ok(replacement) => {
                    relay.push(crate::layer::timelines::SemaphoreReplacement {
                        canonical: acquire.canonical,
                        replacement,
                    });
                    waits.push(acquire.semaphore);
                    signals.push(replacement);
                }
                Err(error) => warnings.push(format!(
                    "swapchain start content relay semaphore could not be created: {error}"
                )),
            }
        }
        let command_buffers = [command_buffer];
        if unsafe { device.reset_fences(&[fence]) }.is_err() {
            for entry in relay {
                unsafe { device.destroy_semaphore(entry.replacement, None) };
            }
            warnings.push("content snapshot fence could not be reset".to_owned());
            return None;
        }
        let submitted = crate::layer::queue::submit_copy_command_buffers(
            device,
            self.queue,
            &command_buffers,
            fence,
            &waits,
            &signals,
        );
        if submitted.is_err() {
            for entry in relay {
                unsafe { device.destroy_semaphore(entry.replacement, None) };
            }
            warnings.push("content snapshot could not be submitted".to_owned());
            return None;
        }
        for entry in &relay {
            crate::layer::state::retain_relay_semaphore(
                self.device.as_raw() as usize,
                entry.replacement.as_raw() as usize,
            );
        }
        let mut copied_image_bytes = 0u64;
        let mut image_full_bytes = 0u64;
        for (_, group) in groups.values() {
            for placement in &group.placements {
                if placement.route != Route::Device {
                    continue;
                }
                image_full_bytes = image_full_bytes.saturating_add(placement.size);
                if !placement.segments.is_empty() {
                    copied_image_bytes = copied_image_bytes.saturating_add(placement.size);
                }
            }
        }
        crate::layer::state::account_copy_detail(
            (buffer_copied, buffer_full),
            (memory_copied, memory_full),
            (copied_image_bytes, image_full_bytes),
        );
        Some(Recorded {
            positions: recorded,
            memories: memory_positions,
            extraction_gaps,
            relay,
        })
    }

    fn alias_buffer(
        &self,
        device: &ash::Device,
        memory: vk::DeviceMemory,
        range_offset: u64,
        size: u64,
        slot: &mut Slot,
        warnings: &mut Vec<String>,
    ) -> Option<(vk::Buffer, u64)> {
        let object = {
            let id = crate::layer::state::tables()
                .handles()
                .id(godray_core::ObjectKind::Memory, memory.as_raw() as usize);
            id.and_then(|id| {
                crate::layer::state::tables()
                    .memory_objects
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get(&id)
                    .copied()
            })
        };
        let Some(object) = object else {
            warnings.push(
                "a sparse memory range names a device memory allocation that no longer exists"
                    .to_owned(),
            );
            return None;
        };
        if range_offset >= object.size {
            warnings.push(
                "a sparse memory range starts past the end of its allocation and was skipped"
                    .to_owned(),
            );
            return None;
        }
        let mut create_size = size;
        for _ in 0..2 {
            let buffer_info = vk::BufferCreateInfo::default()
                .size(create_size)
                .usage(vk::BufferUsageFlags::TRANSFER_SRC)
                .sharing_mode(vk::SharingMode::EXCLUSIVE);
            let buffer = match unsafe { device.create_buffer(&buffer_info, None) } {
                Ok(buffer) => buffer,
                Err(error) => {
                    warnings.push(format!("sparse memory readback buffer failed: {error}"));
                    return None;
                }
            };
            let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
            if requirements.memory_type_bits & (1 << object.memory_type_index) == 0 {
                warnings.push(
                    "sparse memory readback cannot alias memory whose type the transfer buffer rejects"
                        .to_owned(),
                );
                unsafe { device.destroy_buffer(buffer, None) };
                return None;
            }
            let alignment = requirements.alignment.max(1);
            let bind_offset = range_offset - range_offset % alignment;
            let head = range_offset - bind_offset;
            let needed = head.saturating_add(size);
            let available = object.size.saturating_sub(bind_offset);
            if needed > create_size || create_size > available {
                unsafe { device.destroy_buffer(buffer, None) };
                if needed > available {
                    warnings.push(
                        "a sparse memory range cannot be read because its aligned alias exceeds the allocation"
                            .to_owned(),
                    );
                    return None;
                }
                create_size = needed;
                continue;
            }
            return match unsafe { device.bind_buffer_memory(buffer, memory, bind_offset) } {
                Ok(()) => {
                    slot.pending_buffers.push(buffer);
                    Some((buffer, head))
                }
                Err(error) => {
                    warnings.push(format!("sparse memory readback bind failed: {error}"));
                    unsafe { device.destroy_buffer(buffer, None) };
                    None
                }
            };
        }
        None
    }

    fn record_host_read_barrier(device: &ash::Device, command_buffer: vk::CommandBuffer) {
        let barrier = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::HOST_READ);
        unsafe {
            device.cmd_pipeline_barrier(
                command_buffer,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &[barrier],
                &[],
                &[],
            )
        };
    }

    fn device_positions<'a>(group: &'a ImageGroup<'a>) -> impl Iterator<Item = usize> + 'a {
        group
            .placements
            .iter()
            .enumerate()
            .filter(|(_, placement)| {
                placement.route == Route::Device && !placement.segments.is_empty()
            })
            .map(|(position, _)| position)
    }

    fn record_single_sample(
        &self,
        device: &ash::Device,
        command_buffer: vk::CommandBuffer,
        slot: &Slot,
        group: &ImageGroup<'_>,
    ) {
        self.record_group_layouts(
            device,
            command_buffer,
            group,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            vk::AccessFlags::TRANSFER_READ,
            true,
        );
        for placement in group.route(Route::Device) {
            if placement.segments.is_empty() {
                continue;
            }
            self.record_image_copy(device, command_buffer, slot, placement);
        }
        self.record_group_layouts(
            device,
            command_buffer,
            group,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            vk::AccessFlags::TRANSFER_READ,
            false,
        );
    }
    fn record_extraction(
        &self,
        device: &ash::Device,
        extractor: &godray_multisample::Extractor,
        command_buffer: vk::CommandBuffer,
        slot: &mut Slot,
        group: &ImageGroup<'_>,
        warnings: &mut Vec<String>,
    ) -> (
        BTreeSet<usize>,
        Vec<(ObjectId, godray_model::vulkan::ContentGap)>,
    ) {
        let request = group.request;
        let depth_or_stencil = group
            .aspects
            .iter()
            .any(|aspect| *aspect != ImageAspect::Color);
        let read_layout = if depth_or_stencil {
            vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL
        } else {
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
        };
        self.record_group_layouts(
            device,
            command_buffer,
            group,
            read_layout,
            vk::AccessFlags::SHADER_READ,
            true,
        );
        let mut recorded = BTreeSet::new();
        let mut gaps: Vec<(ObjectId, godray_model::vulkan::ContentGap)> = Vec::new();
        for position in Self::device_positions(group) {
            let placement = group.placements[position];
            let Some(packing) = godray_multisample::SamplePacking::of(
                placement.request.format,
                placement.request.aspect,
            ) else {
                warnings.push(format!(
                    "image #{} sample {} layer {} has no multisample packing for its aspect, so it was not extracted",
                    request.id, placement.sample, placement.array_layer
                ));
                gaps.push((
                    request.id,
                    godray_model::vulkan::ContentGap::UnpackableSamples,
                ));
                continue;
            };
            let aspect = aspect_flags(placement.request.aspect);
            let Some(view_format) = godray_multisample::sample_view_format(
                placement.request.format,
                placement.request.aspect,
                placement.request.vk_format.as_raw() as u32,
            ) else {
                warnings.push(format!(
                    "image #{} {} aspect has no per-sample extraction view format, so sample {} layer {} was not extracted",
                    request.id,
                    placement.request.aspect.name(),
                    placement.sample,
                    placement.array_layer
                ));
                gaps.push((
                    request.id,
                    godray_model::vulkan::ContentGap::ExtractionViewFormat,
                ));
                continue;
            };
            let view_format = vk::Format::from_raw(view_format as i32);
            let extent = request
                .layout
                .pixel_level_extent(request.extent, placement.mip_level);
            let view = unsafe {
                device.create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(request.image)
                        .view_type(vk::ImageViewType::TYPE_2D_ARRAY)
                        .format(view_format)
                        .subresource_range(
                            vk::ImageSubresourceRange::default()
                                .aspect_mask(aspect)
                                .base_mip_level(placement.mip_level)
                                .level_count(1)
                                .base_array_layer(placement.array_layer)
                                .layer_count(1),
                        ),
                    None,
                )
            };
            let view = match view {
                Ok(view) => view,
                Err(error) => {
                    warnings.push(format!(
                        "image #{} extraction view failed: {error}, so sample {} layer {} was not captured",
                        request.id, placement.sample, placement.array_layer
                    ));
                    gaps.push((
                        request.id,
                        godray_model::vulkan::ContentGap::ExtractionViewFailed,
                    ));
                    continue;
                }
            };
            let set_layouts = [extractor.set_layout()];
            let allocate = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(
                    slot.commands
                        .as_ref()
                        .map_or(vk::DescriptorPool::null(), |commands| commands.descriptors),
                )
                .set_layouts(&set_layouts);
            let sets = match unsafe { device.allocate_descriptor_sets(&allocate) } {
                Ok(sets) => sets,
                Err(error) => {
                    warnings.push(format!(
                        "content snapshot descriptor allocation failed: {error}, so sample {} layer {} of image #{} was not captured",
                        placement.sample, placement.array_layer, request.id
                    ));
                    gaps.push((
                        request.id,
                        godray_model::vulkan::ContentGap::DescriptorExhausted,
                    ));
                    unsafe { device.destroy_image_view(view, None) };
                    break;
                }
            };
            let set = sets[0];
            let mut image_info = vk::DescriptorImageInfo::default();
            let mut buffer_info = vk::DescriptorBufferInfo::default();
            let writes = godray_multisample::extract_descriptor_writes(
                set,
                view,
                read_layout,
                slot.stagings[placement.block].buffer,
                &mut image_info,
                &mut buffer_info,
            );
            unsafe { device.update_descriptor_sets(&writes, &[]) };
            match extractor.record(
                device,
                command_buffer,
                set,
                packing,
                [0, 0],
                extent[0],
                extent[1],
                placement.sample,
                placement.block_offset,
            ) {
                Ok(()) => {
                    recorded.insert(position);
                }
                Err(error) => {
                    warnings.push(format!(
                        "content snapshot extraction failed: {error}, so sample {} layer {} of image #{} was not captured",
                        placement.sample, placement.array_layer, request.id
                    ));
                    gaps.push((
                        request.id,
                        godray_model::vulkan::ContentGap::ExtractorUnavailable,
                    ));
                }
            }
            slot.pending_views.push(view);
        }
        self.record_group_layouts(
            device,
            command_buffer,
            group,
            read_layout,
            vk::AccessFlags::SHADER_READ,
            false,
        );
        (recorded, gaps)
    }

    fn record_sampled_migration(
        &self,
        device: &ash::Device,
        extractor: &godray_multisample::SampledExtractor,
        command_buffer: vk::CommandBuffer,
        slot: &mut Slot,
        group: &ImageGroup<'_>,
        external_format: u64,
        warnings: &mut Vec<String>,
    ) -> (
        BTreeSet<usize>,
        Vec<(ObjectId, godray_model::vulkan::ContentGap)>,
    ) {
        let request = group.request;
        let Some(properties) = crate::layer::android::resolve(external_format) else {
            warnings.push(format!(
                "image #{} uses external format {external_format} whose Android hardware buffer properties were never queried, so its content was not sampled",
                request.id
            ));
            return (
                BTreeSet::new(),
                vec![(
                    request.id,
                    godray_model::vulkan::ContentGap::ExtractorUnavailable,
                )],
            );
        };
        let read_layout = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
        self.record_group_layouts(
            device,
            command_buffer,
            group,
            read_layout,
            vk::AccessFlags::SHADER_READ,
            true,
        );
        let external = vk::ExternalFormatANDROID::default().external_format(external_format);
        let mut conversion_info = vk::SamplerYcbcrConversionCreateInfo::default()
            .format(vk::Format::UNDEFINED)
            .ycbcr_model(vk::SamplerYcbcrModelConversion::from_raw(
                properties.ycbcr_model as i32,
            ))
            .ycbcr_range(vk::SamplerYcbcrRange::from_raw(
                properties.ycbcr_range as i32,
            ))
            .components(vk::ComponentMapping {
                r: vk::ComponentSwizzle::from_raw(properties.components[0] as i32),
                g: vk::ComponentSwizzle::from_raw(properties.components[1] as i32),
                b: vk::ComponentSwizzle::from_raw(properties.components[2] as i32),
                a: vk::ComponentSwizzle::from_raw(properties.components[3] as i32),
            })
            .x_chroma_offset(vk::ChromaLocation::from_raw(
                properties.x_chroma_offset as i32,
            ))
            .y_chroma_offset(vk::ChromaLocation::from_raw(
                properties.y_chroma_offset as i32,
            ))
            .chroma_filter(vk::Filter::LINEAR)
            .force_explicit_reconstruction(false);
        conversion_info.p_next =
            (&external as *const vk::ExternalFormatANDROID).cast::<std::ffi::c_void>();
        let conversion = match unsafe {
            device.create_sampler_ycbcr_conversion(&conversion_info, None)
        } {
            Ok(conversion) => conversion,
            Err(error) => {
                warnings.push(format!(
                    "image #{} external format sampler YCbCr conversion failed: {error}, so its content was not sampled",
                    request.id
                ));
                return (
                    BTreeSet::new(),
                    vec![(
                        request.id,
                        godray_model::vulkan::ContentGap::ExtractorUnavailable,
                    )],
                );
            }
        };
        let ycbcr_info = vk::SamplerYcbcrConversionInfo::default().conversion(conversion);
        let mut sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::NEAREST)
            .min_filter(vk::Filter::NEAREST)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .min_lod(0.0)
            .max_lod(0.0);
        sampler_info.p_next =
            (&ycbcr_info as *const vk::SamplerYcbcrConversionInfo).cast::<std::ffi::c_void>();
        let sampler = match unsafe { device.create_sampler(&sampler_info, None) } {
            Ok(sampler) => {
                slot.pending_samplers.push(sampler);
                slot.pending_conversions.push(conversion);
                sampler
            }
            Err(error) => {
                warnings.push(format!(
                    "image #{} external format sampler creation failed: {error}, so its content was not sampled",
                    request.id
                ));
                unsafe { device.destroy_sampler_ycbcr_conversion(conversion, None) };
                return (
                    BTreeSet::new(),
                    vec![(
                        request.id,
                        godray_model::vulkan::ContentGap::ExtractorUnavailable,
                    )],
                );
            }
        };
        let _ = external;
        let mut recorded = BTreeSet::new();
        let mut gaps = Vec::new();
        for position in Self::device_positions(group) {
            let placement = group.placements[position];
            let extent = request
                .layout
                .pixel_level_extent(request.extent, placement.mip_level);
            let mut view_info = vk::ImageViewCreateInfo::default()
                .image(request.image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(vk::Format::UNDEFINED)
                .subresource_range(
                    vk::ImageSubresourceRange::default()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .base_mip_level(placement.mip_level)
                        .level_count(1)
                        .base_array_layer(placement.array_layer)
                        .layer_count(1),
                );
            view_info.p_next =
                (&ycbcr_info as *const vk::SamplerYcbcrConversionInfo).cast::<std::ffi::c_void>();
            let view = match unsafe { device.create_image_view(&view_info, None) } {
                Ok(view) => view,
                Err(error) => {
                    warnings.push(format!(
                        "image #{} external format view creation failed: {error}, so its content was not sampled",
                        request.id
                    ));
                    gaps.push((
                        request.id,
                        godray_model::vulkan::ContentGap::ExtractorUnavailable,
                    ));
                    continue;
                }
            };
            slot.pending_views.push(view);
            let set_layouts = [extractor.set_layout()];
            let allocate = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(
                    slot.commands
                        .as_ref()
                        .map_or(vk::DescriptorPool::null(), |commands| commands.descriptors),
                )
                .set_layouts(&set_layouts);
            let sets = match unsafe { device.allocate_descriptor_sets(&allocate) } {
                Ok(sets) => sets,
                Err(error) => {
                    warnings.push(format!(
                        "image #{} external format descriptor allocation failed: {error}, so its content was not sampled",
                        request.id
                    ));
                    gaps.push((
                        request.id,
                        godray_model::vulkan::ContentGap::DescriptorExhausted,
                    ));
                    break;
                }
            };
            let Some(offset_vec4) = u32::try_from(placement.block_offset / 16).ok() else {
                warnings.push(format!(
                    "image #{} external format staging offset exceeds the compute shader range",
                    request.id
                ));
                gaps.push((
                    request.id,
                    godray_model::vulkan::ContentGap::ExtractorUnavailable,
                ));
                continue;
            };
            let set = sets[0];
            let mut image_info = vk::DescriptorImageInfo::default();
            let mut sampler_info = vk::DescriptorImageInfo::default();
            let mut buffer_info = vk::DescriptorBufferInfo::default();
            let writes = godray_multisample::sample_descriptor_writes(
                set,
                view,
                sampler,
                read_layout,
                slot.stagings[placement.block].buffer,
                &mut image_info,
                &mut sampler_info,
                &mut buffer_info,
            );
            unsafe { device.update_descriptor_sets(&writes, &[]) };
            match extractor.record(
                device,
                command_buffer,
                set,
                [0, 0],
                extent[0],
                extent[1],
                [request.extent[0], request.extent[1]],
                offset_vec4,
            ) {
                Ok(()) => {
                    recorded.insert(position);
                }
                Err(error) => {
                    warnings.push(format!(
                        "image #{} external format sampling failed: {error}, so its content was not sampled",
                        request.id
                    ));
                    gaps.push((
                        request.id,
                        godray_model::vulkan::ContentGap::ExtractorUnavailable,
                    ));
                }
            }
        }
        self.record_group_layouts(
            device,
            command_buffer,
            group,
            read_layout,
            vk::AccessFlags::SHADER_READ,
            false,
        );
        (recorded, gaps)
    }

    fn record_group_layouts(
        &self,
        device: &ash::Device,
        command_buffer: vk::CommandBuffer,
        group: &ImageGroup<'_>,
        target: vk::ImageLayout,
        access: vk::AccessFlags,
        forward: bool,
    ) {
        let request = group.request;
        let aspects = aspect_bits(&group.aspects);
        let combined = !self.features.separate_depth_stencil_layouts
            && aspects == aspect_flag(ImageAspect::Depth) | aspect_flag(ImageAspect::Stencil);
        let ranges = &group.device;
        for layout in ranges {
            let mut range = layout.range;
            if combined {
                if range.aspect != aspect_flag(ImageAspect::Depth) {
                    continue;
                }
                range.aspect = aspects;
            }
            let recorded = image_layout(layout.layout);
            let (old, new, source_access, destination_access) = if forward {
                (recorded, target, vk::AccessFlags::MEMORY_WRITE, access)
            } else {
                (
                    target,
                    recorded,
                    access | vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                )
            };
            barrier(
                device,
                command_buffer,
                request.image,
                old,
                new,
                concrete_range(&range, request.mip_levels, request.array_layers),
                source_access,
                destination_access,
            );
        }
    }

    fn record_image_copy(
        &self,
        device: &ash::Device,
        command_buffer: vk::CommandBuffer,
        slot: &Slot,
        placement: &Placement<ImageRequest>,
    ) {
        let request = placement.request.clone();
        let geometry = request.layout.geometry(request.extent, placement.mip_level);
        let extent = geometry.copy_extent;
        let region = vk::BufferImageCopy::default()
            .buffer_offset(placement.block_offset)
            .buffer_row_length(0)
            .buffer_image_height(0)
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(aspect_flags(request.aspect))
                    .mip_level(placement.mip_level)
                    .base_array_layer(placement.array_layer)
                    .layer_count(1),
            )
            .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
            .image_extent(vk::Extent3D {
                width: extent[0],
                height: extent[1],
                depth: extent[2],
            });
        unsafe {
            device.cmd_copy_image_to_buffer(
                command_buffer,
                request.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                slot.stagings[placement.block].buffer,
                &[region],
            )
        };
    }

    fn record_availability(device: &ash::Device, command_buffer: vk::CommandBuffer) {
        let barrier = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ);
        unsafe {
            device.cmd_pipeline_barrier(
                command_buffer,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[barrier],
                &[],
                &[],
            )
        };
    }

    fn adopt_dispatch(device: vk::Device, command_buffer: vk::CommandBuffer) {
        let dispatch = unsafe { *(device.as_raw() as *const usize) };
        let object = command_buffer.as_raw() as *mut usize;
        unsafe { *object = dispatch };
    }

    fn host_written_content(
        &self,
        device: &ash::Device,
        mappings: &HashMap<usize, crate::layer::memory::Mapping>,
        buffers: &[Placement<BufferRequest>],
        memories: &[Placement<MemoryChunk>],
        memory_items: &[(ObjectId, usize)],
        buffer_items: &[usize],
        items: &mut [Option<Item>],
        warnings: &mut Vec<String>,
    ) {
        let mut mapped: Vec<(vk::DeviceMemory, u64)> = Vec::new();
        let mut memory_view =
            |memory: vk::DeviceMemory, start: u64, size: u64| -> Option<(usize, (u64, u64))> {
                if let Some(mapping) = mappings.get(&(memory.as_raw() as usize))
                    && mapping.covers(start, size)
                {
                    return Some((
                        mapping.real_at(start) as usize,
                        (mapping.offset, mapping.end()),
                    ));
                }
                let pointer = unsafe {
                    device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                }
                .ok()?;
                mapped.push((memory, start));
                Some((pointer as usize + start as usize, (0, u64::MAX)))
            };
        for (position, placement) in buffers.iter().enumerate() {
            if placement.route != Route::Host {
                continue;
            }
            if placement.segments.is_empty() {
                if placement.size == 0 {
                    if let Some(Some(item)) = items.get_mut(buffer_items[position]) {
                        item.buffer_pieces = Some(PieceSet {
                            size: 0,
                            pieces: Vec::new(),
                        });
                    }
                    continue;
                }
                let anchor = crate::layer::dirty::baseline_buffer_keys(
                    placement.request.id,
                    0,
                    placement.size,
                );
                assert!(
                    anchor.iter().map(|span| span.len).sum::<u64>() == placement.size,
                    "godray inherit host copy plan implies full baseline buffer coverage"
                );
                if let Some(Some(item)) = items.get_mut(buffer_items[position]) {
                    item.buffer_pieces = Some(PieceSet::keys(placement.size, &anchor));
                }
                continue;
            }
            let Some((memory, bind)) = placement.request.host_read else {
                continue;
            };
            let Some((base, window)) = memory_view(memory, bind, placement.size) else {
                warnings.push(format!(
                    "buffer #{} lives in host written memory that could not be mapped at the snapshot boundary, so its content was not captured",
                    placement.request.id
                ));
                continue;
            };
            crate::layer::coherence::invalidate_read(
                memory.as_raw() as usize,
                bind,
                bind.saturating_add(placement.size),
                Some(window),
            );
            let copied_len: u64 = placement.segments.iter().map(|&(_, len)| len).sum();
            let mut data = Vec::with_capacity(copied_len as usize);
            let mut copied_offsets: Vec<u64> = Vec::with_capacity(placement.segments.len());
            let mut run = 0u64;
            for &(start, len) in &placement.segments {
                copied_offsets.push(run);
                data.extend_from_slice(unsafe {
                    std::slice::from_raw_parts((base + start as usize) as *const u8, len as usize)
                });
                run += len;
            }
            crate::layer::state::account_stitch(copied_len);
            crate::layer::state::account_copy(copied_len, placement.size);
            if let Some(Some(item)) = items.get_mut(buffer_items[position]) {
                let bytes = Arc::new(data);
                let buffer_id = placement.request.id;
                let set = compose_pieces(
                    placement.size,
                    &placement.segments,
                    {
                        let bytes = Arc::clone(&bytes);
                        let offsets = copied_offsets.clone();
                        let starts: Vec<u64> =
                            placement.segments.iter().map(|&(start, _)| start).collect();
                        move |start, _len| {
                            let position = starts
                                .iter()
                                .position(|&candidate| candidate == start)
                                .expect("godray host copy composition visits each copied segment");
                            PieceSource::Bytes {
                                bytes: Arc::clone(&bytes),
                                offset: offsets[position],
                            }
                        }
                    },
                    move |start, len| {
                        crate::layer::dirty::baseline_buffer_keys(buffer_id, start, start + len)
                    },
                );
                item.buffer_pieces = Some(set);
            }
        }
        for placement in memories {
            if placement.route != Route::Host {
                continue;
            }
            let Some((_, first)) = memory_items
                .iter()
                .find(|(id, _)| *id == placement.request.id)
            else {
                continue;
            };
            if placement.segments.is_empty() {
                let anchor = crate::layer::dirty::baseline_memory_keys(
                    placement.request.id,
                    placement.request.range_offset,
                    placement.request.range_offset,
                    placement
                        .request
                        .range_offset
                        .saturating_add(placement.size),
                );
                assert!(
                    anchor.iter().map(|span| span.len).sum::<u64>() == placement.size,
                    "godray inherit host copy plan implies full baseline memory coverage"
                );
                if let Some(Some(item)) = items.get_mut(*first)
                    && let Some(layer) = item.layers.get_mut(placement.request.index)
                {
                    *layer = Some(PieceSet::keys(placement.size, &anchor));
                }
                continue;
            }
            let Some((base, window)) = memory_view(
                placement.request.memory,
                placement.request.range_offset,
                placement.size,
            ) else {
                warnings.push(format!(
                    "memory #{} host written range could not be mapped at the snapshot boundary, so its content was not captured",
                    placement.request.id
                ));
                continue;
            };
            crate::layer::coherence::invalidate_read(
                placement.request.memory.as_raw() as usize,
                placement.request.range_offset,
                placement
                    .request
                    .range_offset
                    .saturating_add(placement.size),
                Some(window),
            );
            let copied_len: u64 = placement.segments.iter().map(|&(_, len)| len).sum();
            let mut data = Vec::with_capacity(copied_len as usize);
            let mut run = 0u64;
            let mut copied_offsets: Vec<u64> = Vec::with_capacity(placement.segments.len());
            for &(start, len) in &placement.segments {
                copied_offsets.push(run);
                data.extend_from_slice(unsafe {
                    std::slice::from_raw_parts((base + start as usize) as *const u8, len as usize)
                });
                run += len;
            }
            crate::layer::state::account_stitch(copied_len);
            crate::layer::state::account_copy(copied_len, placement.size);
            if let Some(Some(item)) = items.get_mut(*first) {
                let bytes = Arc::new(data);
                let memory_id = placement.request.id;
                let range_offset = placement.request.range_offset;
                let set = compose_pieces(
                    placement.size,
                    &placement.segments,
                    {
                        let bytes = Arc::clone(&bytes);
                        let offsets = copied_offsets.clone();
                        let starts: Vec<u64> =
                            placement.segments.iter().map(|&(start, _)| start).collect();
                        move |start, _len| {
                            let position = starts
                                .iter()
                                .position(|&candidate| candidate == start)
                                .expect("godray host copy composition visits each copied segment");
                            PieceSource::Bytes {
                                bytes: Arc::clone(&bytes),
                                offset: offsets[position],
                            }
                        }
                    },
                    move |start, len| {
                        crate::layer::dirty::baseline_memory_keys(
                            memory_id,
                            range_offset,
                            range_offset + start,
                            range_offset + start + len,
                        )
                    },
                );
                if let Some(layer) = item.layers.get_mut(placement.request.index) {
                    *layer = Some(set);
                }
            }
        }
        for (memory, _) in mapped {
            unsafe { device.unmap_memory(memory) };
        }
    }

    fn host_content(
        &self,
        device: &ash::Device,
        mappings: &HashMap<usize, crate::layer::memory::Mapping>,
        groups: &BTreeMap<ObjectId, (usize, &ImageGroup<'_>)>,
        items: &mut [Option<Item>],
        warnings: &mut Vec<String>,
    ) {
        for (id, (first, group)) in groups {
            if group.host.is_empty() {
                continue;
            }
            if let Some(pointer) = group.request.android {
                android_content(pointer, *id, *first, group, items, warnings);
                continue;
            }
            let Some(host) = group.request.memory else {
                warnings.push(format!(
                    "image #{id} has no device layout yet and its memory is not host visible, so its content could not be captured"
                ));
                if let Some(Some(item)) = items.get_mut(*first) {
                    item.push_gap(godray_model::vulkan::ContentGap::HostUnreachable);
                }
                continue;
            };
            let Some((view, owned)) = self.map_host(device, mappings, &host, group, warnings, *id)
            else {
                if let Some(Some(item)) = items.get_mut(*first) {
                    item.push_gap(godray_model::vulkan::ContentGap::HostUnreachable);
                }
                continue;
            };
            for (index, placement) in group.placements.iter().enumerate() {
                if placement.route != Route::Host {
                    continue;
                }
                match read_host_placement(&view, &host, placement) {
                    Some(data) => {
                        let length_match = data.len() as u64 == placement.size;
                        if !length_match {
                            warnings.push(format!(
                                "image #{id} subresource mip {} layer {} was read from host memory with a length that does not match its footprint",
                                placement.mip_level, placement.array_layer
                            ));
                            if let Some(Some(item)) = items.get_mut(*first) {
                                item.push_gap(godray_model::vulkan::ContentGap::HostUnreachable);
                            }
                        }
                        if let Some(Some(item)) = items.get_mut(*first) {
                            crate::layer::state::account_stitch(placement.size);
                            let bytes = Arc::new(data);
                            if let Some(layer) = item.layers.get_mut(index) {
                                *layer = Some(PieceSet::bytes(placement.size, bytes));
                            }
                        }
                    }
                    None => {
                        warnings.push(format!(
                            "image #{id} subresource mip {} layer {} could not be read from host memory",
                            placement.mip_level, placement.array_layer
                        ));
                        if let Some(Some(item)) = items.get_mut(*first) {
                            item.push_gap(godray_model::vulkan::ContentGap::HostUnreachable);
                        }
                    }
                }
            }
            if owned {
                unsafe { device.unmap_memory(host.memory) };
            }
        }
    }

    fn map_host(
        &self,
        device: &ash::Device,
        mappings: &HashMap<usize, crate::layer::memory::Mapping>,
        host: &HostMemory,
        group: &ImageGroup<'_>,
        warnings: &mut Vec<String>,
        id: ObjectId,
    ) -> Option<(HostView, bool)> {
        let end = group
            .placements
            .iter()
            .filter(|placement| placement.route == Route::Host)
            .filter_map(|placement| {
                let memory = placement.request.subresources.as_ref()?;
                let entry = memory.find(
                    aspect_flag(placement.request.aspect),
                    placement.mip_level,
                    placement.array_layer,
                )?;
                Some(
                    host.offset
                        .saturating_add(entry.offset)
                        .saturating_add(entry.size),
                )
            })
            .max()?;
        let start = host.offset;
        let (view, owned) = match mappings.get(&(host.memory.as_raw() as usize)) {
            Some(mapping) if mapping.covers(start, end.saturating_sub(start)) => (
                HostView {
                    pointer: mapping.real_at(start),
                    start,
                    end,
                },
                false,
            ),
            Some(_) => {
                warnings.push(format!(
                    "image #{id} lives in memory the application mapped over a range that does not cover it, so its content could not be captured"
                ));
                return None;
            }
            None => {
                let pointer = match unsafe {
                    device.map_memory(host.memory, 0, host.size, vk::MemoryMapFlags::empty())
                } {
                    Ok(pointer) => pointer,
                    Err(error) => {
                        warnings.push(format!(
                            "image #{id} host memory could not be mapped: {error}"
                        ));
                        return None;
                    }
                };
                (
                    HostView {
                        pointer: pointer.cast::<u8>(),
                        start: 0,
                        end: host.size,
                    },
                    true,
                )
            }
        };
        crate::layer::coherence::invalidate_read(
            host.memory.as_raw() as usize,
            view.start,
            view.end,
            Some((view.start, view.end)),
        );
        Some((view, owned))
    }
}

fn android_content(
    pointer: usize,
    id: ObjectId,
    first: usize,
    group: &ImageGroup<'_>,
    items: &mut [Option<Item>],
    warnings: &mut Vec<String>,
) {
    let locked = match crate::layer::android::lock_planes(pointer) {
        Ok(locked) => locked,
        Err(message) => {
            warnings.push(format!("image #{id} {message}"));
            if let Some(Some(item)) = items.get_mut(first) {
                item.push_gap(godray_model::vulkan::ContentGap::HostUnreachable);
            }
            return;
        }
    };
    for (index, placement) in group.placements.iter().enumerate() {
        if placement.route != Route::Host {
            continue;
        }
        let plane_index = placement.request.aspect.plane().unwrap_or(0) as usize;
        let Some(plane) = locked.plane(plane_index) else {
            warnings.push(format!(
                "image #{id} {} aspect names hardware buffer plane {plane_index}, which the locked buffer does not provide",
                placement.request.aspect.name()
            ));
            if let Some(Some(item)) = items.get_mut(first) {
                item.push_gap(godray_model::vulkan::ContentGap::HostUnreachable);
            }
            continue;
        };
        let Some(data) = crate::layer::android::pack_plane(
            plane,
            placement.request.layout,
            placement.request.extent,
        ) else {
            warnings.push(format!(
                "image #{id} {} aspect hardware buffer plane could not be packed to its tight layout",
                placement.request.aspect.name()
            ));
            if let Some(Some(item)) = items.get_mut(first) {
                item.push_gap(godray_model::vulkan::ContentGap::HostUnreachable);
            }
            continue;
        };
        let length = data.len() as u64;
        if length != placement.size {
            warnings.push(format!(
                "image #{id} {} aspect hardware buffer plane packed {length} bytes instead of its {} byte footprint",
                placement.request.aspect.name(),
                placement.size
            ));
            if let Some(Some(item)) = items.get_mut(first) {
                item.push_gap(godray_model::vulkan::ContentGap::HostUnreachable);
            }
            continue;
        }
        if let Some(Some(item)) = items.get_mut(first) {
            crate::layer::state::account_stitch(length);
            let bytes = Arc::new(data);
            if let Some(layer) = item.layers.get_mut(index) {
                *layer = Some(PieceSet::bytes(length, bytes));
            }
        }
    }
}

impl Pending {
    pub fn new(stage: ContentStage, frame_index: u32, content: Option<ContentStream>) -> Self {
        Self {
            sequence: 0,
            stage,
            frame_index,
            content,
            warnings: Vec::new(),
            device_resources: BTreeSet::new(),
            memories: BTreeSet::new(),
            items: Vec::new(),
            hosts: Vec::new(),
            reads: Vec::new(),
            relay_replacements: Vec::new(),
        }
    }

    pub fn merge(&mut self, mut other: Self) {
        let item_base = self.items.len();
        for item in &mut other.reads {
            for index in &mut item.items {
                *index += item_base;
            }
        }
        for index in &mut other.hosts {
            *index += item_base;
        }
        self.items.append(&mut other.items);
        self.hosts.append(&mut other.hosts);
        self.reads.append(&mut other.reads);
        self.device_resources.append(&mut other.device_resources);
        self.memories.append(&mut other.memories);
        self.warnings.append(&mut other.warnings);
        self.relay_replacements
            .append(&mut other.relay_replacements);
    }
}

struct HostView {
    pointer: *const u8,
    start: u64,
    end: u64,
}

impl HostView {
    fn bytes(&self, offset: u64, size: u64) -> Option<&[u8]> {
        if offset < self.start || offset.saturating_add(size) > self.end {
            return None;
        }
        let delta = usize::try_from(offset - self.start).ok()?;
        let length = usize::try_from(size).ok()?;
        Some(unsafe { std::slice::from_raw_parts(self.pointer.add(delta), length) })
    }
}

fn read_host_placement(
    view: &HostView,
    host: &HostMemory,
    placement: &Placement<ImageRequest>,
) -> Option<Vec<u8>> {
    let request = &placement.request;
    let memory = request.subresources.as_ref()?;
    let entry = memory.find(
        aspect_flag(request.aspect),
        placement.mip_level,
        placement.array_layer,
    )?;
    let layout = request.layout;
    let level = layout.pixel_level_extent(request.extent, placement.mip_level);
    let element = layout.extent(level);
    let pitch = u64::from(element[0].saturating_mul(layout.element_bytes));
    let rows = u64::from(element[1]);
    let slices = u64::from(element[2]);
    let mut data = Vec::with_capacity(usize::try_from(pitch * rows * slices).ok()?);
    for slice in 0..slices {
        for row in 0..rows {
            let offset = host
                .offset
                .saturating_add(entry.offset)
                .saturating_add(slice.saturating_mul(entry.depth_pitch))
                .saturating_add(row.saturating_mul(entry.row_pitch));
            data.extend_from_slice(view.bytes(offset, pitch)?);
        }
    }
    Some(data)
}

#[derive(Clone, Copy, Default)]
struct Block {
    capacity: u64,
    cursor: u64,
}

struct Packer {
    blocks: Vec<Block>,
    capacity: u64,
}

impl Packer {
    fn tier(plan: &Plan) -> u64 {
        fn largest_of<T>(placements: &[Placement<T>]) -> u64 {
            placements
                .iter()
                .filter(|placement| placement.route == Route::Device)
                .map(|placement| placement.size)
                .max()
                .unwrap_or(0)
        }
        let largest = largest_of(&plan.buffers)
            .max(largest_of(&plan.memories))
            .max(largest_of(&plan.images))
            .max(1);
        for tier in STAGING_TIERS {
            if largest <= tier && plan.total.div_ceil(tier) <= STAGING_MAX_BLOCKS {
                return tier;
            }
        }
        *STAGING_TIERS.last().expect("godray staging tiers exist")
    }

    fn assign<'a, T: 'a>(&mut self, placements: impl Iterator<Item = &'a mut Placement<T>>) {
        for placement in placements {
            let size = placement.size.max(1);
            if self.blocks.is_empty() {
                self.blocks.push(Block {
                    capacity: self.capacity.max(align(size)),
                    cursor: 0,
                });
            }
            let index = self.blocks.len() - 1;
            let block = self.blocks[index];
            let end = block.cursor.saturating_add(size);
            if end > block.capacity {
                let capacity = self.capacity.max(align(size));
                self.blocks.push(Block {
                    capacity,
                    cursor: 0,
                });
            }
            let index = self.blocks.len() - 1;
            let block = self.blocks.last_mut().expect("godray staging block exists");
            placement.block = index;
            placement.block_offset = block.cursor;
            block.cursor = align(block.cursor.saturating_add(size));
        }
    }
}

impl Staging {
    fn create(
        device: &ash::Device,
        snapshot: &Snapshot,
        size: u64,
        warnings: &mut Vec<String>,
    ) -> Option<Staging> {
        let size = size.max(1);
        let buffer_info = vk::BufferCreateInfo::default()
            .size(size)
            .usage(vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::STORAGE_BUFFER)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let buffer = match unsafe { device.create_buffer(&buffer_info, None) } {
            Ok(buffer) => buffer,
            Err(error) => {
                warnings.push(format!("content snapshot staging buffer failed: {error}"));
                return None;
            }
        };
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        let properties = snapshot.memory_properties();
        let selected = properties.memory_types[..properties.memory_type_count as usize]
            .iter()
            .enumerate()
            .filter(|(index, _)| requirements.memory_type_bits & (1 << index) != 0)
            .filter(|(_, memory_type)| {
                memory_type
                    .property_flags
                    .contains(vk::MemoryPropertyFlags::HOST_VISIBLE)
            })
            .max_by_key(|(_, memory_type)| {
                u8::from(
                    memory_type
                        .property_flags
                        .contains(vk::MemoryPropertyFlags::HOST_CACHED),
                ) * 2
                    + u8::from(
                        memory_type
                            .property_flags
                            .contains(vk::MemoryPropertyFlags::HOST_COHERENT),
                    )
            })
            .map(|(index, memory_type)| {
                (
                    index as u32,
                    memory_type
                        .property_flags
                        .contains(vk::MemoryPropertyFlags::HOST_COHERENT),
                )
            });
        let Some((memory_type_index, host_coherent)) = selected else {
            warnings.push(
                "content snapshot found no host visible memory for its staging buffer".to_owned(),
            );
            unsafe { device.destroy_buffer(buffer, None) };
            return None;
        };
        let allocate_info = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(memory_type_index);
        let memory = match unsafe { device.allocate_memory(&allocate_info, None) } {
            Ok(memory) => memory,
            Err(error) => {
                warnings.push(format!("content snapshot staging memory failed: {error}"));
                unsafe { device.destroy_buffer(buffer, None) };
                return None;
            }
        };
        match unsafe { device.bind_buffer_memory(buffer, memory, 0) } {
            Ok(()) => Some(Staging {
                buffer,
                memory,
                host_coherent,
                size,
            }),
            Err(error) => {
                warnings.push(format!("content snapshot staging bind failed: {error}"));
                unsafe {
                    device.free_memory(memory, None);
                    device.destroy_buffer(buffer, None);
                }
                None
            }
        }
    }
}

enum Collect {
    Finished(Option<Vec<Vec<u8>>>),
    Running,
}

impl Snapshot {
    fn memory_properties(&self) -> vk::PhysicalDeviceMemoryProperties {
        let mut properties = vk::PhysicalDeviceMemoryProperties::default();
        unsafe {
            (self.instance.get_physical_device_memory_properties)(
                self.physical_device,
                &mut properties,
            )
        };
        properties
    }

    pub fn read_ranges(
        &self,
        ranges: &[(vk::Buffer, u64, u64)],
        warnings: &mut Vec<String>,
    ) -> Option<Vec<Vec<u8>>> {
        if ranges.is_empty() {
            return Some(Vec::new());
        }
        let device = &*self.ash;
        let mut total = 0u64;
        let mut spans = Vec::with_capacity(ranges.len());
        for &(_, _, size) in ranges {
            spans.push(total);
            total = align(total.saturating_add(size));
        }
        let staging = Staging::create(device, self, total, warnings)?;
        let outcome = self.record_ranges(device, &staging, ranges, &spans, warnings);
        let result = match outcome {
            None => None,
            Some((pool, fence)) => {
                match self.collect_ranges(device, &staging, fence, ranges, &spans, warnings) {
                    Collect::Finished(collected) => {
                        unsafe { device.destroy_command_pool(pool, None) };
                        collected
                    }
                    Collect::Running => {
                        return None;
                    }
                }
            }
        };
        unsafe {
            device.destroy_buffer(staging.buffer, None);
            device.free_memory(staging.memory, None);
        }
        result
    }

    fn record_ranges(
        &self,
        device: &ash::Device,
        staging: &Staging,
        ranges: &[(vk::Buffer, u64, u64)],
        spans: &[u64],
        warnings: &mut Vec<String>,
    ) -> Option<(vk::CommandPool, vk::Fence)> {
        let pool_info = vk::CommandPoolCreateInfo::default()
            .queue_family_index(self.family)
            .flags(vk::CommandPoolCreateFlags::TRANSIENT);
        let pool = match unsafe { device.create_command_pool(&pool_info, None) } {
            Ok(pool) => pool,
            Err(error) => {
                warnings.push(format!("indirect readback command pool failed: {error}"));
                return None;
            }
        };
        let result = self.record_ranges_inner(device, pool, staging, ranges, spans, warnings);
        if result.is_none() {
            unsafe { device.destroy_command_pool(pool, None) };
            return None;
        }
        result.map(|fence| (pool, fence))
    }

    fn record_ranges_inner(
        &self,
        device: &ash::Device,
        pool: vk::CommandPool,
        staging: &Staging,
        ranges: &[(vk::Buffer, u64, u64)],
        spans: &[u64],
        warnings: &mut Vec<String>,
    ) -> Option<vk::Fence> {
        let allocate_info = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        let buffers = match unsafe { device.allocate_command_buffers(&allocate_info) } {
            Ok(buffers) => buffers,
            Err(error) => {
                warnings.push(format!("indirect readback command buffer failed: {error}"));
                return None;
            }
        };
        let command_buffer = buffers[0];
        let fence = match unsafe { device.create_fence(&vk::FenceCreateInfo::default(), None) } {
            Ok(fence) => fence,
            Err(error) => {
                warnings.push(format!("indirect readback fence failed: {error}"));
                unsafe { device.free_command_buffers(pool, &buffers) };
                return None;
            }
        };
        let mut failed = false;
        Snapshot::adopt_dispatch(self.device, command_buffer);
        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        if unsafe { device.begin_command_buffer(command_buffer, &begin) }.is_err() {
            warnings.push("indirect readback command buffer could not be recorded".to_owned());
            failed = true;
        }
        if !failed {
            Snapshot::record_availability(device, command_buffer);
            for (index, &(source, source_offset, size)) in ranges.iter().enumerate() {
                let region = vk::BufferCopy::default()
                    .src_offset(source_offset)
                    .dst_offset(spans[index])
                    .size(size);
                unsafe {
                    device.cmd_copy_buffer(command_buffer, source, staging.buffer, &[region])
                };
            }
            Snapshot::record_host_read_barrier(device, command_buffer);
            if unsafe { device.end_command_buffer(command_buffer) }.is_err() {
                warnings.push("indirect readback command buffer could not be recorded".to_owned());
                failed = true;
            }
        }
        if !failed && unsafe { device.reset_fences(&[fence]) }.is_err() {
            warnings.push("indirect readback fence could not be reset".to_owned());
            failed = true;
        }
        if !failed {
            let command_buffers = [command_buffer];
            let outcome = crate::layer::queue::submit_copy_command_buffers(
                device,
                self.queue,
                &command_buffers,
                fence,
                &[],
                &[],
            );
            if outcome.is_err() {
                warnings.push("indirect readback could not be submitted".to_owned());
                failed = true;
            }
        }
        if failed {
            unsafe {
                device.destroy_fence(fence, None);
                device.free_command_buffers(pool, &buffers);
            }
            return None;
        }
        Some(fence)
    }

    fn collect_ranges(
        &self,
        device: &ash::Device,
        staging: &Staging,
        fence: vk::Fence,
        ranges: &[(vk::Buffer, u64, u64)],
        spans: &[u64],
        warnings: &mut Vec<String>,
    ) -> Collect {
        let status = unsafe { device.wait_for_fences(&[fence], true, FENCE_TIMEOUT_NANOSECONDS) };
        if status.is_err() {
            warnings.push(format!(
                "indirect readback did not finish ({status:?}) and was abandoned with its fence, command pool and staging memory kept allocated instead of racing the driver"
            ));
            return Collect::Running;
        }
        unsafe { device.destroy_fence(fence, None) };
        let pointer = match unsafe {
            device.map_memory(staging.memory, 0, staging.size, vk::MemoryMapFlags::empty())
        } {
            Ok(pointer) => pointer.cast::<u8>(),
            Err(error) => {
                warnings.push(format!("indirect readback staging map failed: {error}"));
                return Collect::Finished(None);
            }
        };
        if !staging.host_coherent {
            let range = vk::MappedMemoryRange::default()
                .memory(staging.memory)
                .offset(0)
                .size(vk::WHOLE_SIZE);
            if let Err(error) = unsafe { device.invalidate_mapped_memory_ranges(&[range]) } {
                warnings.push(format!(
                    "indirect readback staging invalidate failed: {error}"
                ));
            }
        }
        let mut output = Vec::with_capacity(ranges.len());
        for (index, &(_, _, size)) in ranges.iter().enumerate() {
            let size = usize::try_from(size).unwrap_or(usize::MAX);
            let start = usize::try_from(spans[index]).unwrap_or(usize::MAX);
            if start.saturating_add(size) > staging.size as usize {
                unsafe { device.unmap_memory(staging.memory) };
                warnings.push("indirect readback staging overflowed its mapping".to_owned());
                return Collect::Finished(None);
            }
            let mut bytes = vec![0u8; size];
            unsafe {
                std::ptr::copy_nonoverlapping(pointer.add(start), bytes.as_mut_ptr(), size);
            }
            output.push(bytes);
        }
        unsafe { device.unmap_memory(staging.memory) };
        Collect::Finished(Some(output))
    }
}

fn group_images<'a>(
    placements: &'a [Placement<ImageRequest>],
) -> BTreeMap<ObjectId, ImageGroup<'a>> {
    let mut groups: BTreeMap<ObjectId, ImageGroup<'a>> = BTreeMap::new();
    for placement in placements {
        let group = groups
            .entry(placement.request.id)
            .or_insert_with(|| ImageGroup {
                request: &placement.request,
                placements: Vec::new(),
                aspects: Vec::new(),
                device: Vec::new(),
                host: Vec::new(),
            });
        if !group.aspects.contains(&placement.request.aspect) {
            group.aspects.push(placement.request.aspect);
        }
        for layout in &placement.request.device {
            if !group.device.contains(layout) {
                group.device.push(*layout);
            }
        }
        for layout in &placement.request.host {
            if !group.host.contains(layout) {
                group.host.push(*layout);
            }
        }
        group.placements.push(placement);
    }
    for group in groups.values_mut() {
        group.device.sort_by_key(layout_key);
        group.host.sort_by_key(layout_key);
    }
    groups
}

fn resolve_count(base: u32, count: u32, limit: u32, remaining: u32) -> u32 {
    if count == remaining {
        limit
    } else {
        base.saturating_add(count).min(limit)
    }
}

fn align(value: u64) -> u64 {
    value.div_ceil(SUBRESOURCE_ALIGNMENT) * SUBRESOURCE_ALIGNMENT
}

fn aspect_flags(aspect: ImageAspect) -> vk::ImageAspectFlags {
    match aspect {
        ImageAspect::Color => vk::ImageAspectFlags::COLOR,
        ImageAspect::Depth => vk::ImageAspectFlags::DEPTH,
        ImageAspect::Stencil => vk::ImageAspectFlags::STENCIL,
        ImageAspect::Plane0 => vk::ImageAspectFlags::PLANE_0,
        ImageAspect::Plane1 => vk::ImageAspectFlags::PLANE_1,
        ImageAspect::Plane2 => vk::ImageAspectFlags::PLANE_2,
    }
}

fn aspect_flag(aspect: ImageAspect) -> u32 {
    godray_model::vulkan::layout::aspect_flag(aspect)
}

fn aspect_bits(aspects: &[ImageAspect]) -> u32 {
    aspects.iter().map(|aspect| aspect_flag(*aspect)).sum()
}

fn image_layout(layout: u32) -> vk::ImageLayout {
    if layout == UNDEFINED_LAYOUT {
        vk::ImageLayout::UNDEFINED
    } else {
        vk::ImageLayout::from_raw(layout as i32)
    }
}

fn concrete_range(
    range: &SubresourceRange,
    mip_levels: u32,
    array_layers: u32,
) -> vk::ImageSubresourceRange {
    let base_mip_level = range.base_mip_level.min(mip_levels.max(1) - 1);
    let base_array_layer = range.base_array_layer.min(array_layers.max(1) - 1);
    let mip_end = resolve_count(
        base_mip_level,
        range.level_count,
        mip_levels,
        REMAINING_MIP_LEVELS,
    )
    .max(base_mip_level + 1)
    .min(mip_levels.max(1));
    let layer_end = resolve_count(
        base_array_layer,
        range.layer_count,
        array_layers,
        REMAINING_ARRAY_LAYERS,
    )
    .max(base_array_layer + 1)
    .min(array_layers.max(1));
    vk::ImageSubresourceRange::default()
        .aspect_mask(vk::ImageAspectFlags::from_raw(range.aspect))
        .base_mip_level(base_mip_level)
        .level_count(mip_end - base_mip_level)
        .base_array_layer(base_array_layer)
        .layer_count(layer_end - base_array_layer)
}

fn barrier(
    device: &ash::Device,
    command_buffer: vk::CommandBuffer,
    image: vk::Image,
    old_layout: vk::ImageLayout,
    new_layout: vk::ImageLayout,
    range: vk::ImageSubresourceRange,
    source_access: vk::AccessFlags,
    destination_access: vk::AccessFlags,
) {
    let barrier = vk::ImageMemoryBarrier::default()
        .old_layout(old_layout)
        .new_layout(new_layout)
        .src_access_mask(source_access)
        .dst_access_mask(destination_access)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(range);
    unsafe {
        device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        )
    };
}
