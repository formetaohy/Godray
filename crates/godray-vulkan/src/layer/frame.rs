use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ash::vk::{self, Handle};
use godray_core::{ObjectId, ObjectKind};
use godray_format::ChunkSpool;
use godray_model::Record;
use godray_model::vulkan::layout::{
    REMAINING_ARRAY_LAYERS, REMAINING_MIP_LEVELS, UNDEFINED_LAYOUT, aspect_flag,
};
use godray_model::vulkan::{
    ContentStage, DescriptorContent, HostEvent, ImageLayout, Object, Present, Recording,
    RecordingBegin, RecordingInheritance, RenderingInheritance, SemaphoreSignal, Submission,
    SubmissionKind,
};

pub use crate::layer::emit::view_range_shared;
use crate::layer::readback::{BufferRequest, CaptureJob, ImageRequest, Snapshot};
use crate::layer::state::{
    ColorState, CommandBufferData, Layer, RecordingBuffer, ResourceEntry, tables,
};

type MemoryRanges = BTreeMap<usize, BTreeMap<ObjectId, Vec<(u64, u64)>>>;
pub enum PresentOutcome {
    Ignored,
    RecordOnly,
    Snapshot(CaptureJob),
    Boundary(CaptureJob),
}

#[derive(Default)]
struct SnapshotGroup {
    buffers: Vec<BufferRequest>,
    images: Vec<ImageRequest>,
    sparse: BTreeSet<ObjectId>,
    resources: BTreeSet<ObjectId>,
    preferred_queue: Option<usize>,
}

struct SnapshotJobRequest {
    targets: BTreeSet<ObjectId>,
    trigger: Option<vk::Queue>,
    stage: ContentStage,
    warnings: Vec<String>,
    flush: bool,
    frame_index: u32,
    relay: BTreeMap<ObjectId, crate::layer::state::AcquiredSemaphore>,
    available: BTreeSet<ObjectId>,
}

impl SnapshotGroup {
    fn note_owner(&mut self, owner: crate::layer::state::Ownership) {
        if let Some(queue) = owner.queue() {
            self.preferred_queue = Some(queue);
        }
    }
}

fn group_sparse(
    grouped: &mut BTreeMap<(usize, Option<u32>), SnapshotGroup>,
    device: usize,
    family: Option<u32>,
    owner: crate::layer::state::Ownership,
    id: ObjectId,
) {
    let group = grouped.entry((device, family)).or_default();
    group.note_owner(owner);
    group.resources.insert(id);
    group.sparse.insert(id);
}

#[derive(Clone, Copy)]
struct Transfer {
    resource: ObjectId,
    source: Option<u32>,
    destination: Option<u32>,
}

fn rendering_inheritance(p_next: *const std::ffi::c_void) -> Option<RenderingInheritance> {
    let pointer = unsafe {
        crate::layer::ffi::chain_find::<vk::CommandBufferInheritanceRenderingInfo<'_>>(
            p_next,
            vk::StructureType::COMMAND_BUFFER_INHERITANCE_RENDERING_INFO.as_raw(),
        )
    }?;
    let info = unsafe { &*pointer };
    let color_formats = if info.p_color_attachment_formats.is_null() {
        Vec::new()
    } else {
        unsafe {
            std::slice::from_raw_parts(
                info.p_color_attachment_formats,
                info.color_attachment_count as usize,
            )
        }
        .iter()
        .map(|format| format.as_raw() as u32)
        .collect()
    };
    Some(RenderingInheritance {
        flags: info.flags.as_raw(),
        view_mask: info.view_mask,
        color_formats,
        depth_format: info.depth_attachment_format.as_raw() as u32,
        stencil_format: info.stencil_attachment_format.as_raw() as u32,
        rasterization_samples: info.rasterization_samples.as_raw(),
    })
}

pub struct SubmitCapture {
    pub recordings: Vec<Recording>,
    pub command_buffer_masks: Vec<u32>,
    pub waits: Vec<SemaphoreSignal>,
    pub signals: Vec<SemaphoreSignal>,
    pub kind: SubmissionKind,
    pub counter_pass_index: Option<u32>,
    pub frame_boundary: Option<godray_model::vulkan::FrameBoundary>,
}

pub struct SubmitReserve {
    pub sequences: Vec<u64>,
    pub queue: u32,
    pub queue_handle: usize,
    pub family: Option<u32>,
    pub descriptor_sequence: u64,
    pub resources: BTreeSet<ObjectId>,
    pub targets: BTreeSet<ObjectId>,
    pub batch: BTreeSet<u32>,
    pub scans: std::sync::Arc<BTreeMap<u32, std::sync::Arc<crate::layer::state::RecordingScan>>>,
    pub job: Option<CaptureJob>,
}

pub enum SubmitPlan {
    Absent,
    Reserved(Box<SubmitReserve>),
}

impl SubmitPlan {
    pub fn sequences(&self) -> &[u64] {
        match self {
            Self::Absent => &[],
            Self::Reserved(reserve) => &reserve.sequences,
        }
    }

    pub fn take_job(&mut self) -> Option<CaptureJob> {
        match self {
            Self::Absent => None,
            Self::Reserved(reserve) => reserve.job.take(),
        }
    }

    fn take_resources(&mut self) -> BTreeSet<ObjectId> {
        match self {
            Self::Absent => BTreeSet::new(),
            Self::Reserved(reserve) => std::mem::take(&mut reserve.resources),
        }
    }
}

pub fn register_command_buffer_shared(
    command_buffer: vk::CommandBuffer,
    id: ObjectId,
    level: u32,
    pool: usize,
    next: Arc<crate::layer::ffi::DeviceNext>,
) {
    tables()
        .command_buffers
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            command_buffer.as_raw() as usize,
            CommandBufferData {
                id,
                recording: 0,
                level,
                pool,
                descriptor_buffers: Vec::new(),
                entry: None,
                next,
                epoch: std::sync::Arc::new(crate::layer::state::CommandBufferEpoch::new()),
            },
        );
}

impl Layer {
    pub fn register_command_buffer(
        &mut self,
        command_buffer: vk::CommandBuffer,
        id: ObjectId,
        level: u32,
        pool: usize,
        next: Arc<crate::layer::ffi::DeviceNext>,
    ) {
        tables()
            .command_buffers
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                command_buffer.as_raw() as usize,
                CommandBufferData {
                    id,
                    recording: 0,
                    level,
                    pool,
                    descriptor_buffers: Vec::new(),
                    entry: None,
                    next,
                    epoch: std::sync::Arc::new(crate::layer::state::CommandBufferEpoch::new()),
                },
            );
    }

    pub fn pipeline_layout_sets(&self, layout: ObjectId) -> Vec<ObjectId> {
        crate::layer::state::pipeline_layout_sets(layout)
    }

    fn push_into(stream: &mut ChunkSpool, record: Record, context: &str) {
        if !crate::layer::state::tables().capturing() {
            return;
        }
        let id = record.chunk_id();
        let outcome = record
            .encode()
            .map_err(|error| format!("{context} record {id} could not be encoded: {error}"))
            .and_then(|payload| {
                stream
                    .push(id, record.category(), &payload)
                    .map_err(|error| format!("{context} record {id} could not be stored: {error}"))
            });
        if let Err(message) = outcome {
            crate::layer::state::capture_fault(message);
        }
    }

    pub(crate) fn next_sequence(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    fn capture_first(&self) -> u32 {
        self.request
            .as_ref()
            .map_or(u32::MAX, |request| request.first_frame)
    }

    fn capture_last(&self) -> u32 {
        self.request
            .as_ref()
            .map_or(0, |request| request.last_frame)
    }

    pub(crate) fn captures_frame(&self) -> bool {
        self.request.as_ref().is_some_and(|request| {
            self.frame_index >= request.first_frame && self.frame_index <= request.last_frame
        })
    }

    fn range_started(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(|request| self.frame_index >= request.first_frame)
    }

    fn poll_live_trigger(&mut self) {
        if self.request.is_some() {
            return;
        }
        let Some(control) = godray_control::global() else {
            return;
        };
        let Some(trigger) = control.try_claim(godray_control::TriggerApi::Vulkan) else {
            return;
        };
        let natural = if self.frame_submitted {
            self.present_count.saturating_add(2)
        } else {
            self.present_count.saturating_add(1)
        };
        let Some(first_frame) = natural.checked_add(trigger.skip) else {
            control.finish(trigger.id, Err("capture frame range overflowed".to_owned()));
            return;
        };
        let Some(last_frame) = first_frame.checked_add(trigger.frames.saturating_sub(1)) else {
            control.finish(trigger.id, Err("capture frame range overflowed".to_owned()));
            return;
        };
        let request = match crate::layer::host::CaptureRequest::new(
            trigger.path.clone(),
            first_frame,
            last_frame,
            trigger.max_bytes,
        ) {
            Ok(request) => request,
            Err(error) => {
                control.finish(trigger.id, Err(error.to_string()));
                return;
            }
        };
        let writer = Arc::new(godray_format::LiveWriter::new(
            &request.path,
            godray_core::GraphicsApi::Vulkan,
            &godray_format::SectionKind::ALL,
            Some(godray_format::SectionKind::Contents),
            request.max_bytes,
        ));
        tables().replace_content(writer);
        tables().set_request(Some(request.clone()));
        self.request = Some(request);
        self.capture_id = Some(trigger.id);
        crate::layer::state::begin_capture_session();
        let mut baseline: HashSet<ObjectId> = tables().pending_read().keys().copied().collect();
        for state in tables()
            .descriptor_sets
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
        {
            for binding in state.bindings.iter() {
                match &binding.content {
                    DescriptorContent::Buffer { buffer, .. }
                    | DescriptorContent::TexelBufferRange { buffer, .. }
                    | DescriptorContent::DeviceAddress { buffer, .. } => {
                        baseline.insert(*buffer);
                    }
                    DescriptorContent::Image { view, sampler, .. } => {
                        baseline.insert(*view);
                        if let Some(sampler) = sampler {
                            baseline.insert(*sampler);
                        }
                    }
                    DescriptorContent::TexelBuffer { view }
                    | DescriptorContent::Tensor { view } => {
                        baseline.insert(*view);
                    }
                    DescriptorContent::AccelerationStructure {
                        acceleration_structure,
                    } => {
                        baseline.insert(*acceleration_structure);
                    }
                    DescriptorContent::Unused | DescriptorContent::InlineUniform { .. } => {}
                }
            }
        }
        self.baseline_objects = baseline;
        self.warning_mark = tables().warning_count();
        self.blocker_mark = tables().blocker_count();
        self.flush_objects();
    }

    pub fn record_host_event(&mut self, event: ObjectId, set: bool) {
        if !self.capturing() || self.boundary_taken {
            return;
        }
        self.ensure_frame_open();
        tables().referenced.insert(event);
        let sequence = self.next_sequence();
        self.extend_frame_stream(Record::HostEvent(HostEvent {
            sequence,
            frame_index: self.frame_index,
            kind: godray_model::vulkan::HostEventKind::Event { event, set },
        }));
    }

    pub fn record_host_wait(&mut self, kind: godray_model::vulkan::HostEventKind) {
        self.scan_watches();
        if !self.capturing() || self.boundary_taken {
            return;
        }
        self.ensure_frame_open();
        let sequence = self.next_sequence();
        self.extend_frame_stream(Record::HostEvent(HostEvent {
            sequence,
            frame_index: self.frame_index,
            kind,
        }));
    }

    pub fn record_host_acceleration(
        &mut self,
        kind: godray_model::vulkan::HostEventKind,
        referenced: &[ObjectId],
    ) {
        self.scan_watches();
        if !self.capturing() || self.boundary_taken {
            return;
        }
        self.ensure_frame_open();
        for id in referenced {
            if !id.is_none() {
                tables().referenced.insert(*id);
            }
        }
        let sequence = self.next_sequence();
        self.extend_frame_stream(Record::HostEvent(HostEvent {
            sequence,
            frame_index: self.frame_index,
            kind,
        }));
    }

    pub fn record_query_pool_reset(&mut self, pool: ObjectId, first: u32, count: u32) {
        if !self.capturing() || self.boundary_taken {
            return;
        }
        self.ensure_frame_open();
        self.frame.insert_host(pool);
        let end = first.saturating_add(count);
        if let Some(indices) = self.frame_queries.get_mut(&pool) {
            indices.retain(|index| *index < first || *index >= end);
        }
        self.frame_queries.retain(|_, indices| !indices.is_empty());
        let sequence = self.next_sequence();
        self.extend_frame_stream(Record::QueryPoolReset(
            godray_model::vulkan::QueryPoolReset {
                sequence,
                pool,
                frame_index: self.frame_index,
                first,
                count,
            },
        ));
    }

    fn commit_submit(
        &mut self,
        ordered: &[u32],
        scans: &BTreeMap<u32, std::sync::Arc<crate::layer::state::RecordingScan>>,
        resources: &BTreeSet<ObjectId>,
        family: Option<u32>,
        queue: usize,
    ) {
        let mut visited = BTreeSet::new();
        let mut updates = Vec::new();
        let mut transfer_raws = Vec::new();
        for recording in ordered {
            crate::layer::scan::collect_recording_updates(
                scans,
                *recording,
                &mut visited,
                &mut updates,
                &mut transfer_raws,
            );
        }
        for (image, range, layout) in updates {
            self.set_image_layouts(image, &range, layout);
        }
        self.claim_ownership(resources, family, queue);
        for (resource, source, destination) in transfer_raws {
            self.apply_transfer(
                Transfer {
                    resource,
                    source,
                    destination,
                },
                family,
                queue,
            );
        }
    }

    fn claim_ownership(
        &mut self,
        resources: &BTreeSet<ObjectId>,
        family: Option<u32>,
        queue: usize,
    ) {
        let Some(family) = family else {
            return;
        };
        for id in resources {
            let Some(current) = self.ownership_entry(*id) else {
                continue;
            };
            self.set_owner(*id, current.claimed(family, queue));
        }
    }

    fn apply_transfer(&mut self, transfer: Transfer, family: Option<u32>, queue: usize) {
        let (device, current) = match tables().resources_read().get(&transfer.resource) {
            Some(ResourceEntry::Buffer { device, owner, .. })
            | Some(ResourceEntry::Image { device, owner, .. }) => (*device, *owner),
            _ => return,
        };
        let destination = match transfer.destination {
            Some(destination) if self.family_flags(device, destination).is_some() => destination,
            _ => {
                self.set_owner(transfer.resource, crate::layer::state::Ownership::Unused);
                return;
            }
        };
        let source = transfer.source.filter(|source| {
            *source != destination && self.family_flags(device, *source).is_some()
        });
        let owner = match source {
            Some(source) if family != Some(destination) => {
                current.released(destination, source, queue)
            }
            _ => current.acquired(destination, queue),
        };
        self.set_owner(transfer.resource, owner);
    }

    fn set_owner(&mut self, id: ObjectId, ownership: crate::layer::state::Ownership) {
        match tables().resources_write().get_mut(&id) {
            Some(ResourceEntry::Buffer { owner, .. })
            | Some(ResourceEntry::Image { owner, .. }) => *owner = ownership,
            _ => {}
        }
    }

    fn ownership_entry(&self, id: ObjectId) -> Option<crate::layer::state::Ownership> {
        match tables().resources_read().get(&id)? {
            ResourceEntry::Buffer { owner, .. } | ResourceEntry::Image { owner, .. } => {
                Some(*owner)
            }
            _ => None,
        }
    }

    fn ownership(&self, id: ObjectId) -> crate::layer::state::Ownership {
        match tables().resources_read().get(&id) {
            Some(ResourceEntry::Buffer { owner, .. })
            | Some(ResourceEntry::Image { owner, .. }) => *owner,
            _ => crate::layer::state::Ownership::Unused,
        }
    }

    pub fn begin_present(&mut self, present: &Present, queue: vk::Queue) -> PresentOutcome {
        if !self.capturing() || self.boundary_taken {
            return PresentOutcome::Ignored;
        }
        self.ensure_frame_open();
        self.seed_sparse_binds(queue);
        for entry in &present.swapchains {
            self.frame.insert_host(entry.image);
        }
        self.scan_watches();
        if self.request.is_none() {
            return PresentOutcome::RecordOnly;
        }
        if self.present_count + 1 < self.capture_first() {
            return PresentOutcome::RecordOnly;
        }
        let job = self.build_job(Some(queue), false, present.presented());
        if self.present_count + 1 < self.capture_last() {
            return PresentOutcome::Snapshot(job);
        }
        PresentOutcome::Boundary(job)
    }
    pub fn finish_present(&mut self, present: Present) {
        if !self.capturing() {
            crate::layer::writerproof::finish_frame();
            return;
        }
        self.drain_diagnostics();
        for entry in &present.swapchains {
            if !entry.image.is_none() {
                self.set_image_layouts(
                    entry.image,
                    &crate::layer::state::present_range(),
                    vk::ImageLayout::PRESENT_SRC_KHR.as_raw() as u32,
                );
            }
        }
        self.presented_image = present.presented();
        self.present_count = self.present_count.saturating_add(1);
        crate::layer::state::note_binary_semaphores(&present.waits, &[]);
        self.extend_frame_stream(Record::Present(present));
        let finished = self
            .request
            .as_ref()
            .is_some_and(|request| self.present_count >= request.last_frame);
        if finished {
            self.boundary_taken = true;
        } else {
            self.rotate_frame();
        }
        self.report_final_overlaps();
        crate::layer::writerproof::finish_frame();
    }

    pub fn plan_submit(
        &mut self,
        queue: vk::Queue,
        submits: &[SubmitCapture],
        scan: crate::layer::scan::SubmitScan,
        resolved_indirect: Vec<crate::layer::scan::ResolvedIndirect>,
    ) -> SubmitPlan {
        crate::layer::dirty::note_scan_writes(&scan.scans, queue.as_raw() as usize);
        if !self.capturing() || self.boundary_taken || submits.is_empty() {
            self.scan_watches();
            return SubmitPlan::Absent;
        }
        self.poll_live_trigger();
        self.ensure_frame_open();
        self.seed_sparse_binds(queue);
        let captures_frame = self.captures_frame();
        for recording in &scan.batch {
            self.frame_recordings.insert(*recording);
            if captures_frame {
                self.submitted_recordings.insert(*recording);
            }
        }
        if captures_frame {
            crate::layer::state::reference_recordings(scan.batch.iter().copied());
        }
        let snapshot_targets = captures_frame.then(|| {
            let mut targets = BTreeSet::new();
            let mut first_use = BTreeSet::new();
            for id in &scan.resources {
                if self.frame_used_resources.insert(*id) {
                    first_use.insert(*id);
                }
                if self.frame.insert(*id) {
                    targets.insert(*id);
                }
            }
            for id in Self::bda_targets() {
                if self.frame.insert(id) {
                    targets.insert(id);
                }
            }
            for id in crate::layer::state::host_descriptor_resources() {
                if self.frame.insert(id) {
                    targets.insert(id);
                }
            }
            for id in crate::layer::state::optical_flow_resources() {
                if self.frame.insert(id) {
                    targets.insert(id);
                }
            }
            crate::layer::state::acceleration_inputs(&mut targets);
            crate::layer::state::micromap_inputs(&mut targets);
            (targets, first_use)
        });
        self.scan_watches();
        if captures_frame {
            for (pool, indices) in scan.queries {
                self.frame_queries.entry(pool).or_default().extend(indices);
            }
        }
        let captures_frame = self.captures_frame();
        if captures_frame {
            self.commit_descriptor_snapshots(scan.descriptor_sets);
        }
        let descriptor_sequence = if captures_frame {
            self.commit_descriptor_buffer_snapshots(scan.descriptor_buffers, scan.write_generation)
        } else {
            self.descriptor_sequence
        };
        let queue_id = self.queue_id_or_none(queue);
        let queue_data = crate::layer::state::queue_data_of(queue);
        if captures_frame
            && let Some(device) = queue_data.as_ref().map(|data| data.device)
            && self.clock_devices.insert(device)
        {
            self.record_query_clock(vk::Device::from_raw(device as u64));
        }
        let mut sequences = Vec::with_capacity(submits.len());
        for _ in submits {
            sequences.push(self.next_sequence());
        }
        let family = queue_data.as_ref().map(|data| data.info.family);
        let first_use = snapshot_targets
            .as_ref()
            .map(|(_, first_use)| first_use.clone())
            .unwrap_or_default();
        let mut target_set = snapshot_targets
            .map(|(targets, _)| targets)
            .unwrap_or_default();
        if captures_frame {
            self.commit_indirect(resolved_indirect, &scan.scans, &mut target_set);
        }
        let instance_pointers = if captures_frame {
            scan.instance_pointers.clone()
        } else {
            Vec::new()
        };
        let dgc_tokens = if captures_frame {
            scan.dgc_tokens.clone()
        } else {
            Vec::new()
        };
        let mut reserve = Box::new(SubmitReserve {
            sequences,
            queue: queue_id,
            queue_handle: queue.as_raw() as usize,
            family,
            descriptor_sequence,
            resources: scan.resources,
            targets: target_set,
            batch: scan.batch,
            scans: scan.scans,
            job: None,
        });
        let queue_handle_raw = queue.as_raw() as usize;
        let waited_now: BTreeSet<ObjectId> = if captures_frame {
            submits
                .iter()
                .flat_map(|submit| submit.waits.iter())
                .map(|wait| wait.semaphore)
                .collect()
        } else {
            BTreeSet::new()
        };
        let waited_before = if captures_frame {
            let waited = self
                .frame_waited_semaphores
                .entry(queue_handle_raw)
                .or_default()
                .clone();
            self.frame_waited_semaphores
                .entry(queue_handle_raw)
                .or_default()
                .extend(waited_now.iter().copied());
            waited
        } else {
            BTreeSet::new()
        };
        if !reserve.targets.is_empty() || !instance_pointers.is_empty() || !dgc_tokens.is_empty() {
            let mut relay = BTreeMap::new();
            let mut available = BTreeSet::new();
            if captures_frame {
                let resources = tables().resources_read();
                for id in &reserve.targets {
                    let Some(ResourceEntry::Image {
                        swapchain: true, ..
                    }) = resources.get(id)
                    else {
                        continue;
                    };
                    let Some(acquired) = self.acquired_semaphores.get(id).copied() else {
                        continue;
                    };
                    if waited_now.contains(&acquired.canonical) {
                        relay.insert(*id, acquired);
                    } else if waited_before.contains(&acquired.canonical) && first_use.contains(id)
                    {
                        available.insert(*id);
                    }
                }
            }
            let mut job = self.snapshot_job(SnapshotJobRequest {
                targets: reserve.targets.clone(),
                trigger: Some(queue),
                stage: ContentStage::Start,
                warnings: Vec::new(),
                flush: false,
                frame_index: self.frame_index,
                relay,
                available,
            });
            job.instance_pointers = instance_pointers;
            job.dgc_tokens = dgc_tokens;
            reserve.job = Some(job);
        }
        SubmitPlan::Reserved(reserve)
    }

    fn commit_indirect(
        &mut self,
        resolved: Vec<crate::layer::scan::ResolvedIndirect>,
        batch_scans: &std::sync::Arc<
            BTreeMap<u32, std::sync::Arc<crate::layer::state::RecordingScan>>,
        >,
        targets: &mut BTreeSet<ObjectId>,
    ) {
        let window = (!self.submitted_recordings.is_empty()).then(|| {
            crate::layer::scan::scan_recordings(
                batch_scans
                    .keys()
                    .chain(self.submitted_recordings.iter())
                    .copied(),
            )
        });
        for scan in resolved {
            let indirect_scan = crate::layer::indirect::IndirectScan {
                recording: scan.recording,
                dispatches: scan.dispatches.clone(),
                range_arrays: scan.range_arrays.clone(),
                memory: scan.memory.clone(),
                structured: Vec::new(),
                reads: Default::default(),
                memory_reads: Default::default(),
                structured_layouts: Default::default(),
                structured_blockers: Vec::new(),
            };
            let mut regions = Vec::new();
            for declaration in &scan.declarations {
                for region in declaration.dispatch.regions() {
                    if !region.buffer.is_none() {
                        regions.push((
                            region.buffer,
                            region.offset,
                            region.offset.saturating_add(region.size),
                        ));
                    }
                }
            }
            let mut blockers = scan.blockers;
            if !self.indirect_blocked.contains(&scan.recording) {
                let window_scans = window.as_ref().unwrap_or(batch_scans);
                blockers.extend(crate::layer::indirect::check_structure_writes(
                    &indirect_scan,
                    &regions,
                    batch_scans,
                    window_scans,
                ));
                if !blockers.is_empty() {
                    self.indirect_blocked.insert(scan.recording);
                }
            }
            for message in blockers {
                self.blocker(message);
            }
            for declaration in scan.declarations {
                if !self
                    .indirect2_declared
                    .insert((scan.recording, declaration.command))
                {
                    continue;
                }
                for region in declaration.dispatch.regions() {
                    if !region.buffer.is_none() && self.frame.insert(region.buffer) {
                        targets.insert(region.buffer);
                    }
                }
                self.extend_frame_stream(Record::Indirect2Layout {
                    recording: scan.recording,
                    command: declaration.command,
                    dispatch: declaration.dispatch,
                });
            }
            for (command, layout) in scan.layouts {
                if !self.acceleration_declared.insert((scan.recording, command)) {
                    continue;
                }
                for range in &layout.ranges {
                    if !range.resource.is_none() && self.frame.insert(range.resource) {
                        targets.insert(range.resource);
                    }
                }
                self.extend_frame_stream(Record::IndirectAccelerationLayout {
                    recording: scan.recording,
                    command,
                    layout,
                });
            }
        }
    }

    pub fn record_sparse_bind(
        &mut self,
        queue: vk::Queue,
        resource_device_index: u32,
        memory_device_index: u32,
        buffers: Vec<godray_model::vulkan::SparseBindBatch>,
        opaque_images: Vec<godray_model::vulkan::SparseBindBatch>,
        images: Vec<godray_model::vulkan::SparseImageBatch>,
        waits: Vec<SemaphoreSignal>,
        signals: Vec<SemaphoreSignal>,
        frame_boundary: Option<godray_model::vulkan::FrameBoundary>,
        _fence: ObjectId,
    ) {
        if !self.capturing() || self.boundary_taken {
            return;
        }
        crate::layer::state::note_dirty_queue(queue);
        self.ensure_frame_open();
        self.seed_sparse_binds(queue);
        let sequence = self.next_sequence();
        let queue_id = self.queue_id_or_none(queue);
        {
            let mut table = tables()
                .sparse_binds
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for batch in buffers.iter().chain(opaque_images.iter()) {
                let entries = table.entry(batch.resource).or_default();
                for bind in &batch.binds {
                    entries.push(crate::layer::state::SparseBindEntry::memory(
                        bind.memory,
                        bind.memory_offset,
                        bind.resource_offset,
                        bind.size,
                    ));
                }
            }
            for batch in &images {
                let entries = table.entry(batch.resource).or_default();
                for bind in &batch.binds {
                    entries.push(crate::layer::state::SparseBindEntry::texel(
                        bind.memory,
                        bind.memory_offset,
                        *bind,
                    ));
                }
            }
        }
        for batch in buffers.iter().chain(opaque_images.iter()) {
            self.frame.insert_host(batch.resource);
            for bind in &batch.binds {
                if let Some(memory) = bind.memory {
                    self.frame.insert_host(memory);
                }
            }
        }
        for batch in &images {
            self.frame.insert_host(batch.resource);
            for bind in &batch.binds {
                if let Some(memory) = bind.memory {
                    self.frame.insert_host(memory);
                }
            }
        }
        crate::layer::state::note_binary_semaphores(&waits, &signals);
        self.extend_frame_stream(Record::SparseBind(godray_model::vulkan::SparseBind {
            sequence,
            queue: queue_id,
            frame_index: self.frame_index,
            resource_device_index,
            memory_device_index,
            buffers,
            opaque_images,
            images,
            waits,
            signals,
            frame_boundary,
        }));
    }

    pub fn record_submit(
        &mut self,
        plan: &mut SubmitPlan,
        submits: Vec<SubmitCapture>,
        fence: ObjectId,
    ) {
        let resources = plan.take_resources();
        let SubmitPlan::Reserved(reserve) = plan else {
            return;
        };
        let sequences = reserve.sequences.clone();
        let queue = reserve.queue;
        let queue_handle = reserve.queue_handle;
        let family = reserve.family;
        let descriptor_sequence = reserve.descriptor_sequence;
        let scans = std::sync::Arc::clone(&reserve.scans);
        if !tables().capturing() {
            return;
        }
        if sequences.len() != submits.len() {
            self.warning(
                "the capture reserved a different number of queue submissions than it recorded"
                    .to_owned(),
            );
            return;
        }
        let last = sequences.len().saturating_sub(1);
        let mut recordings = Vec::new();
        for (position, (submit, sequence)) in submits
            .into_iter()
            .zip(sequences.iter().copied())
            .enumerate()
        {
            recordings.extend(submit.recordings.iter().copied());
            crate::layer::state::note_binary_semaphores(&submit.waits, &submit.signals);
            self.extend_frame_stream(Record::Submit(Submission {
                sequence,
                queue,
                frame_index: self.frame_index,
                descriptor_sequence,
                kind: submit.kind,
                command_buffers: submit.recordings,
                command_buffer_device_masks: submit.command_buffer_masks,
                waits: submit.waits,
                signals: submit.signals,
                fence: if position == last {
                    fence
                } else {
                    ObjectId::NONE
                },
                counter_pass_index: submit.counter_pass_index,
                frame_boundary: submit.frame_boundary,
            }));
        }
        let ordered: Vec<u32> = recordings
            .iter()
            .map(|recording| recording.recording)
            .collect();
        self.commit_submit(&ordered, &scans, &resources, family, queue_handle);
        if tables().capturing() {
            crate::layer::dirty::merge_scan_writes(&scans);
            crate::layer::dirty::translate_scan_writes(&scans);
        }
        for recording in &recordings {
            let entry = tables()
                .recordings_read()
                .get(&recording.recording)
                .cloned();
            if let Some(entry) = entry {
                crate::layer::state::lock_recording(&entry).submitted = true;
            }
        }
        self.frame_submitted = true;
    }

    fn merge_queries(&mut self, recordings: &BTreeSet<u32>) {
        for (pool, indices) in crate::layer::scan::merged_queries(recordings) {
            self.frame_queries.entry(pool).or_default().extend(indices);
        }
    }

    fn commit_descriptor_snapshots(
        &mut self,
        snapshots: Vec<(
            ObjectId,
            u32,
            std::sync::Arc<Vec<godray_model::vulkan::DescriptorBindingContent>>,
        )>,
    ) {
        if !self.capturing() {
            return;
        }
        for (set, generation, bindings) in snapshots {
            let already = {
                let sequences = tables()
                    .descriptor_sequences
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                sequences.contains_key(&(set, generation))
            };
            if already {
                continue;
            }
            self.descriptor_sequence = self
                .descriptor_sequence
                .checked_add(1)
                .expect("godray descriptor snapshot ids exhausted");
            let sequence = self.descriptor_sequence;
            tables()
                .descriptor_sequences
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert((set, generation), sequence);
            self.record(Record::DescriptorSetSnapshot {
                set,
                sequence,
                bindings: (*bindings).clone(),
            });
        }
    }

    fn commit_descriptor_buffer_snapshots(
        &mut self,
        snapshots: Vec<crate::layer::scan::DescriptorBufferScan>,
        write_generation: u64,
    ) -> u64 {
        if !self.capturing() {
            return self.descriptor_sequence;
        }
        for scan in snapshots {
            let crate::layer::scan::DescriptorBufferScan {
                buffer,
                offset,
                layout,
                resolved,
            } = scan;
            if let Some((generation, _)) = self
                .descriptor_buffer_sequences
                .get(&(buffer, offset, layout))
                && *generation == write_generation
            {
                continue;
            }
            let resolved = match resolved {
                Ok(resolved) => resolved,
                Err(reason) => {
                    self.blocker(reason);
                    continue;
                }
            };
            if resolved.bindings.is_empty() {
                self.blocker(format!(
                    "descriptor buffer #{buffer} at offset {offset} holds no captured descriptor writes, so its content cannot be replayed"
                ));
                continue;
            }
            if resolved.missing != 0 {
                self.warning(format!(
                    "descriptor buffer #{buffer} at offset {offset} leaves {} of the descriptors of set layout #{layout} unwritten",
                    resolved.missing
                ));
            }
            self.descriptor_sequence = self
                .descriptor_sequence
                .checked_add(1)
                .expect("godray descriptor snapshot ids exhausted");
            let sequence = self.descriptor_sequence;
            self.descriptor_buffer_sequences
                .insert((buffer, offset, layout), (write_generation, sequence));
            self.record(Record::DescriptorBufferSet {
                buffer,
                offset,
                layout,
                sequence,
                set: godray_model::vulkan::DescriptorSetContent::new(
                    resolved.counts,
                    resolved.bindings,
                ),
            });
        }
        self.descriptor_sequence
    }

    pub fn prepare_flush(&mut self, queue: Option<vk::Queue>) -> Option<CaptureJob> {
        if !self.capturing() || self.boundary_taken || self.request.is_none() {
            return None;
        }
        if self.captures_frame() {
            if self.frame_open {
                self.scan_watches();
                self.drain_diagnostics();
                self.extend_frame_stream(Record::FrameEnd(self.frame_index));
                self.frame_open = false;
                tables().set_diagnostic_frame(0);
            } else {
                self.scan_watches();
                self.boundary_taken = true;
                return Some(self.snapshot_job(SnapshotJobRequest {
                    targets: BTreeSet::new(),
                    trigger: queue,
                    stage: ContentStage::End,
                    warnings: Vec::new(),
                    flush: false,
                    frame_index: self.capture_last(),
                    relay: BTreeMap::new(),
                    available: BTreeSet::new(),
                }));
            }
            self.boundary_taken = true;
            return Some(self.build_job(queue, true, self.presented_image));
        }
        if !self.frame_open {
            if self.last_frames.is_empty() {
                return None;
            }
            self.frames = std::mem::replace(&mut self.last_frames, self.frames.fork());
            for id in std::mem::take(&mut self.last_referenced) {
                tables().referenced.insert(id);
            }
            self.frame_recordings = std::mem::take(&mut self.last_frame_recordings);
            crate::layer::state::reference_recordings(
                self.frame_recordings
                    .iter()
                    .chain(self.last_submitted_recordings.iter())
                    .copied(),
            );
            let recordings = self.frame_recordings.clone();
            let resources = crate::layer::scan::frame_resource_set(&recordings);
            self.frame.insert_all(resources);
            self.merge_queries(&recordings);
            self.scan_watches();
            self.frame_open = true;
        }
        self.boundary_taken = true;
        Some(self.build_job(queue, true, self.presented_image))
    }

    fn rotate_frame(&mut self) {
        crate::layer::state::clear_discovered_targets();
        if self.captures_frame() {
            self.drain_diagnostics();
            self.extend_frame_stream(Record::FrameEnd(self.frame_index));
            tables().set_diagnostic_frame(0);
            self.frame_recordings.clear();
            self.host_written.extend(self.frame.drain_host());
            self.frame.clear();
            drop(tables().referenced.take());
        } else {
            self.last_frames = std::mem::replace(&mut self.frames, self.last_frames.fork());
            self.last_referenced = tables().referenced.take();
            self.last_frame_recordings = std::mem::take(&mut self.frame_recordings);
            self.last_submitted_recordings = std::mem::take(&mut self.submitted_recordings);
        }
        self.frame_open = false;
        self.frame_submitted = false;
        self.frame_queries.clear();
        self.prune_recordings();
    }

    fn prune_recordings(&mut self) {
        self.retain_recordings();
    }

    fn build_job(
        &mut self,
        trigger: Option<vk::Queue>,
        flush: bool,
        presented: Option<ObjectId>,
    ) -> CaptureJob {
        let mut warnings = Vec::new();
        if flush {
            warnings.push(
                "the capture ended before the requested frame was presented; the recorded frame was written instead"
                    .to_owned(),
            );
        }
        let mut targets: BTreeSet<ObjectId> = self.frame.iter().collect();
        targets.extend(self.host_written.iter().copied());
        targets.extend(Self::bda_targets());
        targets.extend(crate::layer::state::discovered_targets());
        crate::layer::state::acceleration_inputs(&mut targets);
        crate::layer::state::micromap_inputs(&mut targets);
        if let Some(presented) = presented.filter(|presented| !presented.is_none()) {
            targets.insert(presented);
        }
        warnings.extend(self.out_of_frame_resources(&targets));
        let mut job = self.snapshot_job(SnapshotJobRequest {
            targets,
            trigger,
            stage: ContentStage::End,
            warnings,
            flush,
            frame_index: self.frame_index,
            relay: BTreeMap::new(),
            available: BTreeSet::new(),
        });
        job.instance_pointers = crate::layer::scan::frame_instance_pointers(&self.frame_recordings);
        job.dgc_tokens = crate::layer::scan::frame_dgc_tokens(&self.frame_recordings);
        job
    }

    fn out_of_frame_resources(&self, targets: &BTreeSet<ObjectId>) -> Vec<String> {
        if self.capture_first() != self.capture_last() {
            return Vec::new();
        }
        let submitted = crate::layer::scan::frame_resource_set(&self.frame_recordings);
        let reachable: BTreeSet<u32> = {
            let recordings = tables().recordings_read();
            recordings
                .iter()
                .filter_map(|(id, entry)| {
                    crate::layer::state::lock_recording(entry)
                        .referenced
                        .then_some(*id)
                })
                .collect()
        };
        let resources = tables().resources_read();
        let mut shown = Vec::new();
        let mut total = 0usize;
        for id in crate::layer::scan::frame_resource_set(&reachable) {
            if targets.contains(&id) || submitted.contains(&id) {
                continue;
            }
            if !matches!(
                resources.get(&id),
                Some(ResourceEntry::Buffer { .. } | ResourceEntry::Image { .. })
            ) {
                continue;
            }
            total = total.saturating_add(1);
            if shown.len() < 8 {
                shown.push(format!("#{id}"));
            }
        }
        if total == 0 {
            return Vec::new();
        }
        vec![format!(
            "the capture recorded {total} buffer or image object(s) that only command buffers this frame did not submit reach, so their content was left out of the capture: {}",
            shown.join(" ")
        )]
    }

    fn snapshot_job(&mut self, request: SnapshotJobRequest) -> CaptureJob {
        let SnapshotJobRequest {
            targets,
            trigger,
            stage,
            mut warnings,
            flush,
            frame_index,
            relay,
            available,
        } = request;
        let mut grouped: BTreeMap<(usize, Option<u32>), SnapshotGroup> = BTreeMap::new();
        if stage == ContentStage::End {
            let sizes: Vec<(ObjectId, u64)> = {
                let resources = tables().resources_read();
                targets
                    .iter()
                    .filter_map(|id| {
                        let entry = resources.get(id)?;
                        resource_content_bytes(entry).map(|bytes| (*id, bytes))
                    })
                    .collect()
            };
            let mut stats = godray_model::ContentCaptureStats::default();
            for (id, bytes) in sizes {
                if crate::layer::dirty::start_captured(id, frame_index) {
                    if let Some(captured) = crate::layer::dirty::start_bytes(id, frame_index) {
                        stats.captured = stats.captured.saturating_add(1);
                        stats.captured_bytes = stats.captured_bytes.saturating_add(captured);
                        if crate::layer::dirty::start_reuses(id, frame_index) {
                            stats.reused = stats.reused.saturating_add(1);
                            stats.reused_bytes = stats.reused_bytes.saturating_add(captured);
                        }
                    } else {
                        stats.skipped = stats.skipped.saturating_add(1);
                        stats.skipped_bytes = stats.skipped_bytes.saturating_add(bytes);
                    }
                } else {
                    stats.skipped = stats.skipped.saturating_add(1);
                    stats.skipped_bytes = stats.skipped_bytes.saturating_add(bytes);
                }
            }
            self.content_stats.insert(frame_index, stats);
        }
        let queries = if stage == ContentStage::End {
            crate::layer::query::Request::requests(&self.frame_queries)
        } else {
            Vec::new()
        };
        for id in &targets {
            self.content_resources.insert(*id);
        }
        let mut skipped_presented = false;
        let mut has_sparse = false;
        for id in targets {
            let owner = self.ownership(id);
            let family = owner.owner_family();
            match tables().resources_read().get(&id).cloned() {
                Some(ResourceEntry::Buffer {
                    device,
                    size,
                    sparse,
                    readable,
                    ..
                }) => {
                    if sparse {
                        has_sparse = true;
                        let known = tables()
                            .sparse_buffers
                            .read()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .contains_key(&id);
                        if !known && let Some(handle) = tables().handles().handle(id) {
                            crate::layer::state::probe_sparse_buffer_shared(
                                vk::Device::from_raw(device as u64),
                                vk::Buffer::from_raw(handle as u64),
                            );
                        }
                        group_sparse(&mut grouped, device, family, owner, id);
                        continue;
                    }
                    if size == 0 || !self.buffer_is_bound(id) {
                        continue;
                    }
                    if !readable {
                        warnings.push(format!(
                            "buffer #{id} has no transfer support on this device and was captured without content"
                        ));
                        continue;
                    }
                    let Some(handle) = tables().handles().handle(id) else {
                        continue;
                    };
                    let host_read = buffer_host_read(id);
                    let group = grouped.entry((device, family)).or_default();
                    group.note_owner(owner);
                    group.resources.insert(id);
                    group.buffers.push(BufferRequest {
                        id,
                        buffer: vk::Buffer::from_raw(handle as u64),
                        size,
                        host_read,
                    });
                }
                Some(ResourceEntry::Image {
                    device,
                    format: vk_format,
                    pixel_format,
                    extent,
                    mip_levels,
                    array_layers,
                    samples,
                    layouts,
                    sparse,
                    swapchain,
                    readable,
                    sampled,
                    mutable,
                    android,
                    sampled_migration,
                    ..
                }) => {
                    if sparse {
                        has_sparse = true;
                        let known = tables()
                            .sparse_images
                            .read()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .contains_key(&id);
                        if !known && let Some(handle) = tables().handles().handle(id) {
                            crate::layer::state::probe_sparse_image_shared(
                                vk::Device::from_raw(device as u64),
                                vk::Image::from_raw(handle as u64),
                            );
                        }
                        group_sparse(&mut grouped, device, family, owner, id);
                        continue;
                    }
                    if swapchain
                        && stage == ContentStage::Start
                        && !relay.contains_key(&id)
                        && !available.contains(&id)
                    {
                        skipped_presented = true;
                        warnings.push(format!(
                            "swapchain image #{id} starts the captured frame but its acquire semaphore is not waited by this frame submission or an earlier submission on the same queue, so its start content was not captured"
                        ));
                        continue;
                    }
                    let Some(format) = pixel_format else {
                        warnings.push(format!(
                            "image #{id} uses a format that godray cannot snapshot"
                        ));
                        continue;
                    };
                    let android_route = android
                        .filter(|import| import.readable)
                        .map(|import| import.pointer)
                        .filter(|_| {
                            !swapchain
                                && mip_levels == 1
                                && array_layers == 1
                                && samples == 1
                                && extent[2] == 1
                        });
                    if !readable && android_route.is_none() && sampled_migration.is_none() {
                        warnings.push(format!(
                            "image #{id} has no transfer support on this device and was captured without content"
                        ));
                        continue;
                    }

                    if !swapchain && !self.image_is_bound(id) {
                        continue;
                    }
                    let Some(handle) = tables().handles().handle(id) else {
                        continue;
                    };
                    let aspects = image_aspects(format);
                    let host_memory = (aspects.len() == 1 && !format.is_compressed())
                        .then(|| self.host_memory_of_image(id))
                        .flatten();
                    let mut requests = Vec::new();
                    for (aspect, layout) in aspects {
                        let mut device = Vec::new();
                        let mut host = Vec::new();
                        let mut host_unreachable = false;
                        if sampled_migration.is_some() {
                            for range in layouts.runs(
                                aspect_flag(aspect),
                                0,
                                REMAINING_MIP_LEVELS,
                                0,
                                REMAINING_ARRAY_LAYERS,
                            ) {
                                device.push(range);
                            }
                        } else if android_route.is_some() {
                            for range in layouts.runs(
                                aspect_flag(aspect),
                                0,
                                REMAINING_MIP_LEVELS,
                                0,
                                REMAINING_ARRAY_LAYERS,
                            ) {
                                host.push(range);
                            }
                        } else {
                            for range in layouts.runs(
                                aspect_flag(aspect),
                                0,
                                REMAINING_MIP_LEVELS,
                                0,
                                REMAINING_ARRAY_LAYERS,
                            ) {
                                let initial = range.layout == UNDEFINED_LAYOUT
                                    || range.layout
                                        == vk::ImageLayout::PREINITIALIZED.as_raw() as u32;
                                if !initial {
                                    device.push(range);
                                } else if range.layout == UNDEFINED_LAYOUT {
                                    continue;
                                } else if host_memory.is_some() {
                                    host.push(range);
                                } else if !host_unreachable {
                                    host_unreachable = true;
                                    warnings.push(format!(
                                        "image #{id} holds host written content that godray can only read from host visible linear memory, so it was captured without content"
                                    ));
                                }
                            }
                        }
                        if device.is_empty() && host.is_empty() {
                            continue;
                        }
                        requests.push((aspect, layout, device, host, host_unreachable));
                    }
                    if requests.is_empty() {
                        continue;
                    }
                    let group = grouped.entry((device, family)).or_default();
                    group.note_owner(owner);
                    group.resources.insert(id);
                    for (aspect, layout, ranges, host, host_unreachable) in requests {
                        group.images.push(ImageRequest {
                            id,
                            image: vk::Image::from_raw(handle as u64),
                            vk_format: vk::Format::from_raw(vk_format as i32),
                            format,
                            aspect,
                            layout,
                            extent,
                            mip_levels,
                            array_layers,
                            samples,
                            sampled,
                            mutable,
                            device: ranges,
                            host,
                            memory: host_memory,
                            android: android_route,
                            sampled_migration,
                            relay_acquire: if swapchain && stage == ContentStage::Start {
                                relay.get(&id).copied()
                            } else {
                                None
                            },
                            subresources: tables()
                                .linear_memory
                                .read()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .get(&id)
                                .cloned(),
                            host_unreachable,
                        });
                    }
                }
                Some(ResourceEntry::Pool { .. }) => {}
                Some(ResourceEntry::View { .. })
                | Some(ResourceEntry::BufferView { .. })
                | Some(ResourceEntry::Other)
                | None => {}
            }
        }
        let mut folded = BTreeMap::new();
        if has_sparse {
            let table = tables()
                .sparse_binds
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            let has_metadata = table.values().flatten().any(|entry| {
                entry
                    .texel
                    .is_some_and(|texel| texel.metadata && entry.memory.is_some())
            });
            if has_metadata {
                warnings.push(
                    "sparse metadata bindings are not captured because their layout is implementation defined"
                        .to_owned(),
                );
            }
            let images = tables()
                .sparse_images
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            for id in crate::layer::sparse::uncovered_aspect(&table, &images) {
                warnings.push(format!(
                    "image #{id} is sparse but the capture holds no memory requirement for one of its bound aspects, so that binding was not captured"
                ));
            }
            let memories = tables()
                .memory_objects
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            folded = crate::layer::sparse::resident_ranges(&table, &images, &memories);
        }
        let memory_plans = self.memory_snapshot_plans(&folded);
        for device in memory_plans.keys() {
            grouped.entry((*device, None)).or_default();
        }
        let mut emitted_devices = std::collections::BTreeSet::new();
        let mut snapshots = Vec::new();
        for ((device_handle, owner), group) in grouped {
            let buffers = group.buffers;
            let images = group.images;
            let mut memory_requests = Vec::new();
            if emitted_devices.insert(device_handle)
                && let Some(memories) = memory_plans.get(&device_handle)
            {
                for (memory, chunks) in memories {
                    if chunks.is_empty() {
                        continue;
                    }
                    let handle = {
                        let objects = tables()
                            .memory_objects
                            .read()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        objects.get(memory).map(|object| object.handle)
                    };
                    let Some(handle) = handle else {
                        continue;
                    };
                    self.content_resources.insert(*memory);
                    memory_requests.push(crate::layer::readback::MemoryRequest {
                        id: *memory,
                        memory: vk::DeviceMemory::from_raw(handle as u64),
                        ranges: chunks.clone(),
                    });
                }
            }
            if buffers.is_empty() && images.is_empty() && memory_requests.is_empty() {
                continue;
            }
            let Some((queue, family)) =
                self.readback_queue(device_handle, owner, group.preferred_queue, trigger)
            else {
                warnings.push(match owner {
                    Some(family) => format!(
                        "{} resource(s) on vk device 0x{device_handle:x} are owned by queue family {family} but godray found no queue in that family, so they were captured without content instead of moving the ownership the application set up",
                        group.resources.len()
                    ),
                    None => format!(
                        "no queue was available to snapshot the content of vk device 0x{device_handle:x}"
                    ),
                });
                continue;
            };
            let snapshot_parts = {
                let registry = tables().registry_read();
                registry.devices.get(&device_handle).map(|device_data| {
                    (
                        Arc::clone(&device_data.next),
                        device_data.instance,
                        device_data.physical_device,
                        device_data.features,
                        Arc::clone(&device_data.ash),
                    )
                })
            };
            let Some((next, instance, physical_device, features, ash)) = snapshot_parts else {
                continue;
            };
            let graphics = self.family_graphics(device_handle, family);
            snapshots.push(Snapshot {
                device: vk::Device::from_raw(device_handle as u64),
                device_index: device_handle,
                next,
                instance,
                physical_device,
                queue,
                family,
                graphics,
                features,
                ash,
                buffers,
                images,
                memories: memory_requests,
            });
        }
        if snapshots.is_empty() && queries.is_empty() {
            if flush {
                warnings.push(
                    "the flushed capture saved no resource content because the recorded resources no longer existed"
                        .to_owned(),
                );
            } else if stage == ContentStage::Start {
                if !skipped_presented {
                    warnings.push(
                        "the captured frame starts with no resource content that needs restoring"
                            .to_owned(),
                    );
                }
            } else {
                warnings.push("the capture saved no resource content".to_owned());
            }
        }
        CaptureJob {
            snapshots,
            queries,
            warnings,
            stage,
            frame_index,
            terminal: flush || (stage == ContentStage::End && frame_index >= self.capture_last()),
            instance_pointers: Vec::new(),
            dgc_tokens: Vec::new(),
        }
    }

    fn bda_targets() -> BTreeSet<ObjectId> {
        let mut targets = BTreeSet::new();
        for memory in crate::layer::writerproof::poisoned_memories() {
            let owners = tables()
                .memory_owners_read()
                .get(&memory)
                .cloned()
                .unwrap_or_default();
            for owner in owners {
                let buffer = crate::layer::state::object_clone_of(owner.resource);
                if matches!(
                    buffer,
                    Some(Object::Buffer(object))
                        if object.contains_usage(u64::from(
                            vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS.as_raw(),
                        ))
                ) {
                    targets.insert(owner.resource);
                }
            }
        }
        targets
    }

    fn memory_snapshot_plans(&self, folded: &MemoryRanges) -> MemoryRanges {
        const MEMORY_RANGE_CHUNK: u64 = 1 << 30;
        let host_writes = tables().host_write_ranges_read();
        let objects = tables()
            .memory_objects
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut ranges_of: BTreeMap<ObjectId, Vec<(u64, u64)>> = BTreeMap::new();
        for memories in folded.values() {
            for (memory, ranges) in memories {
                ranges_of.entry(*memory).or_default().extend(ranges);
            }
        }
        for (memory, object) in objects.iter() {
            if ranges_of.contains_key(memory) {
                continue;
            }
            let accumulated = host_writes.of(*memory);
            if accumulated.is_empty() {
                continue;
            }
            let ranges: Vec<(u64, u64)> = accumulated
                .iter()
                .filter_map(|&(start, end)| {
                    let end = end.min(object.size);
                    let start = start.min(end);
                    (end > start).then_some((start, end - start))
                })
                .collect();
            if !ranges.is_empty() {
                ranges_of.entry(*memory).or_default().extend(ranges);
            }
        }
        let mut per_device: MemoryRanges = BTreeMap::new();
        for (memory, mut ranges) in ranges_of {
            let Some(object) = objects.get(&memory) else {
                continue;
            };
            crate::layer::sparse::merge_ranges(&mut ranges);
            let mut chunks = Vec::new();
            for (offset, size) in ranges {
                if offset >= object.size {
                    continue;
                }
                let mut position = offset;
                let mut remaining = size.min(object.size - offset);
                while remaining > 0 {
                    let chunk = remaining.min(MEMORY_RANGE_CHUNK);
                    chunks.push((position, chunk));
                    position += chunk;
                    remaining -= chunk;
                }
            }
            if chunks.is_empty() {
                continue;
            }
            per_device
                .entry(object.device)
                .or_default()
                .insert(memory, chunks);
        }
        per_device
    }

    fn readback_queue(
        &self,
        device: usize,
        owner: Option<u32>,
        preferred: Option<usize>,
        trigger: Option<vk::Queue>,
    ) -> Option<(vk::Queue, u32)> {
        let Some(owner) = owner else {
            return self.queue_for_device(device, trigger);
        };
        let registry = tables().registry_read();
        let handle = preferred
            .filter(|handle| {
                registry
                    .queues
                    .get(handle)
                    .is_some_and(|data| data.device == device && data.info.family == owner)
            })
            .or_else(|| {
                registry
                    .queues
                    .iter()
                    .find(|(_, data)| data.device == device && data.info.family == owner)
                    .map(|(handle, _)| *handle)
            })?;
        Some((vk::Queue::from_raw(handle as u64), owner))
    }

    pub fn queue_for_device(
        &self,
        device: usize,
        trigger: Option<vk::Queue>,
    ) -> Option<(vk::Queue, u32)> {
        if let Some(queue) = trigger
            && let Some(data) = crate::layer::state::queue_data_of(queue)
            && data.device == device
        {
            return Some((queue, data.info.family));
        }
        let candidates: Vec<(usize, u32)> = {
            let registry = tables().registry_read();
            registry
                .queues
                .iter()
                .filter(|(_, data)| data.device == device)
                .map(|(handle, data)| (*handle, data.info.family))
                .collect()
        };
        candidates
            .iter()
            .max_by_key(|(_, family)| u8::from(self.family_graphics(device, *family)))
            .map(|(handle, family)| (vk::Queue::from_raw(*handle as u64), *family))
    }

    fn family_flags(&self, device: usize, family: u32) -> Option<u32> {
        let registry = tables().registry_read();
        let physical = registry.devices.get(&device)?.physical_device;
        registry
            .physical_devices
            .get(&(physical.as_raw() as usize))?
            .queue_families
            .iter()
            .find(|candidate| candidate.index == family)
            .map(|candidate| candidate.flags)
    }

    fn family_graphics(&self, device: usize, family: u32) -> bool {
        self.family_flags(device, family)
            .is_some_and(|flags| flags & vk::QueueFlags::GRAPHICS.as_raw() != 0)
    }

    fn buffer_is_bound(&self, id: ObjectId) -> bool {
        matches!(
            tables().pending_read().get(&id).map(|entry| &entry.object),
            Some(Object::Buffer(buffer)) if buffer.memory.memory.is_some()
        )
    }

    fn image_is_bound(&self, id: ObjectId) -> bool {
        matches!(
            tables().pending_read().get(&id).map(|entry| &entry.object),
            Some(Object::Image(image)) if image.memory.memory.is_some()
        )
    }

    pub fn complete(
        &mut self,
        counters: (u64, u64, u64),
    ) -> Option<(u64, Result<PathBuf, String>)> {
        self.finish(counters)
    }

    pub fn activate_capture(&mut self) {
        tables().activate_capture();
        self.gate.open();
    }

    pub fn emergency_capture(&mut self) {
        if !self.capturing() || tables().capture_faulted() {
            return;
        }
        if self.frame_open {
            self.drain_diagnostics();
        }
        if self.frame_open {
            self.extend_frame_stream(Record::FrameEnd(self.frame_index));
            self.frame_open = false;
        }
        self.drain_warnings();
        self.drain_diagnostics();
        self.flush_objects();
        let Some((path, max_bytes)) = self
            .request
            .as_ref()
            .map(|request| (request.path.clone(), request.max_bytes))
        else {
            return;
        };
        let content = Arc::new(godray_format::LiveWriter::new(
            &path,
            godray_core::GraphicsApi::Vulkan,
            &godray_format::SectionKind::ALL,
            Some(godray_format::SectionKind::Contents),
            max_bytes,
        ));
        tables().replace_content(content);
        tables().finish_capture();
        let capture_id = self.capture_id.take();
        let result = match crate::layer::state::detach_capture(self) {
            Ok(Some(payload)) => crate::layer::finalize::submit(payload),
            Ok(None) => Err("capture ended without an output path".to_owned()),
            Err(error) => Err(format!("capture could not be detached: {error}")),
        };
        if let Some(id) = capture_id
            && let Some(control) = godray_control::global()
        {
            match result {
                Ok(path) => control.finish(id, Ok(path)),
                Err(message) => control.finish(id, Err(message)),
            }
        }
        self.request = None;
    }

    fn record_micromap_prestate(&mut self) {
        let builds_table: BTreeMap<ObjectId, Vec<godray_model::vulkan::MicromapBuild>> =
            tables().micromap_builds_read().clone();
        let mut micromaps: Vec<ObjectId> = builds_table
            .keys()
            .copied()
            .filter(|micromap| tables().pending_read().contains_key(micromap))
            .collect();
        micromaps.sort();
        for micromap in micromaps {
            let Some(first) = builds_table.get(&micromap).and_then(|chain| chain.first()) else {
                continue;
            };
            if first.mode != vk::BuildMicromapModeEXT::BUILD.as_raw() as u32 {
                self.blocker(format!(
                    "micromap #{micromap} was only ever updated before the captured frame and the capture holds no build to reconstruct it from"
                ));
                continue;
            }
            let builds = builds_table.get(&micromap).cloned().unwrap_or_default();
            self.record(Record::MicromapBuilds { micromap, builds });
        }
    }

    fn record_acceleration_prestate(&mut self) {
        let builds_table: BTreeMap<
            ObjectId,
            Vec<godray_model::vulkan::AccelerationStructureBuild>,
        > = tables().acceleration_builds_read().clone();
        let mut structures: Vec<ObjectId> = builds_table
            .keys()
            .copied()
            .filter(|structure| tables().pending_read().contains_key(structure))
            .collect();
        structures.sort();
        for structure in structures {
            let Some(first) = builds_table.get(&structure).and_then(|chain| chain.first()) else {
                continue;
            };
            if first.mode == vk::BuildAccelerationStructureModeKHR::UPDATE.as_raw() as u32 {
                self.blocker(format!(
                    "acceleration structure #{structure} was only ever updated before the captured frame and the capture holds no build to reconstruct it from"
                ));
                continue;
            }
            let builds = builds_table.get(&structure).cloned().unwrap_or_default();
            self.record(Record::AccelerationStructureBuilds { structure, builds });
        }
    }

    pub(crate) fn ensure_frame_open(&mut self) {
        if self.frame_open {
            return;
        }
        if self.captures_frame() && self.present_count == 0 {
            crate::layer::writerproof::finish_frame();
        }
        self.frame_index = self.present_count + 1;
        tables().set_diagnostic_frame(if self.captures_frame() {
            self.frame_index
        } else {
            0
        });
        self.frame.clear();
        self.frame_queries.clear();
        self.clock_devices.clear();
        self.frame_used_resources.clear();
        self.frame_waited_semaphores.clear();
        tables()
            .descriptor_sequences
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        if self.captures_frame() {
            self.last_frames = self.last_frames.fork();
            self.last_referenced.clear();
            self.last_frame_recordings.clear();
            self.last_submitted_recordings.clear();
        }
        self.extend_frame_stream(Record::FrameBegin(self.frame_index));
        let signaled = crate::layer::state::binary_semaphore_snapshot();
        if !signaled.is_empty() {
            self.extend_frame_stream(Record::FrameSemaphores {
                frame: self.frame_index,
                signaled,
            });
        }
        let timelines = crate::layer::state::timeline_semaphore_snapshot();
        if !timelines.is_empty() {
            self.extend_frame_stream(Record::FrameTimeline {
                frame: self.frame_index,
                values: timelines,
            });
        }
        self.frame_open = true;
        self.seed_event_states();
    }

    fn seed_event_states(&mut self) {
        if !self.captures_frame() {
            return;
        }
        let mut states = Vec::new();
        {
            let pending = tables().pending_write();
            let registry = tables().registry_read();
            for (id, entry) in pending.iter() {
                if !matches!(entry.object, Object::Event(_)) {
                    continue;
                }
                let Some(handle) = tables().handles().handle(*id) else {
                    continue;
                };
                let Some((raw, device)) = entry.device.and_then(|index| {
                    registry
                        .devices
                        .iter()
                        .find(|(_, data)| data.index == index)
                        .map(|(raw, data)| (*raw, data))
                }) else {
                    continue;
                };
                let event = vk::Event::from_raw(handle as u64);
                let status = unsafe {
                    (device.next.get_event_status)(vk::Device::from_raw(raw as u64), event)
                };
                let signaled = match status {
                    vk::Result::EVENT_SET => true,
                    vk::Result::EVENT_RESET => false,
                    _ => continue,
                };
                states.push((*id, signaled));
            }
        }
        if states.is_empty() {
            return;
        }
        let sequence = self.next_sequence();
        self.extend_frame_stream(Record::EventStates(godray_model::vulkan::EventStates {
            sequence,
            frame_index: self.frame_index,
            states,
        }));
    }

    fn seed_sparse_binds(&mut self, queue: vk::Queue) {
        if self.sparse_seed_done || !self.range_started() {
            return;
        }
        self.sparse_seed_done = true;
        let queue_device = crate::layer::state::queue_data_of(queue)
            .map(|data| data.device)
            .expect("godray capture only seeds sparse binds on registered queues");
        let table = tables()
            .sparse_binds
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if table.is_empty() {
            return;
        }
        let resources = tables().resources_read();
        let mut buffers = Vec::new();
        let mut opaque_images = Vec::new();
        let mut images = Vec::new();
        for (resource, entries) in table.iter() {
            let Some(entry) = resources.get(resource) else {
                continue;
            };
            if entry.device() != Some(queue_device) {
                continue;
            }
            let image = matches!(entry, ResourceEntry::Image { .. });
            let mut memory_binds = Vec::new();
            let mut texel_binds = Vec::new();
            for entry in entries {
                if let Some(memory) = entry.memory
                    && !resources.contains_key(&memory)
                {
                    continue;
                }
                match entry.texel {
                    Some(texel) => texel_binds.push(godray_model::vulkan::SparseImageBind {
                        aspect: texel.aspect,
                        mip_level: texel.mip_level,
                        array_layer: texel.array_layer,
                        offset: texel.offset,
                        extent: texel.extent,
                        memory: entry.memory,
                        memory_offset: entry.memory_offset,
                        metadata: texel.metadata,
                    }),
                    None => memory_binds.push(godray_model::vulkan::SparseMemoryBind {
                        resource_offset: entry.resource_offset,
                        size: entry.size,
                        memory: entry.memory,
                        memory_offset: entry.memory_offset,
                    }),
                }
            }
            if !memory_binds.is_empty() {
                let batch = godray_model::vulkan::SparseBindBatch {
                    resource: *resource,
                    binds: memory_binds,
                };
                if image {
                    opaque_images.push(batch);
                } else {
                    buffers.push(batch);
                }
            }
            if !texel_binds.is_empty() {
                images.push(godray_model::vulkan::SparseImageBatch {
                    resource: *resource,
                    binds: texel_binds,
                });
            }
        }
        drop(resources);
        drop(table);
        if buffers.is_empty() && opaque_images.is_empty() && images.is_empty() {
            return;
        }
        let queue_id = self.queue_id_or_none(queue);
        let sequence = self.next_sequence();
        self.extend_frame_stream(Record::SparseBind(godray_model::vulkan::SparseBind {
            sequence,
            queue: queue_id,
            frame_index: self.frame_index,
            resource_device_index: 0,
            memory_device_index: 0,
            buffers,
            opaque_images,
            images,
            waits: Vec::new(),
            signals: Vec::new(),
            frame_boundary: None,
        }));
    }

    fn drain_diagnostics(&mut self) {
        if !self.capturing() {
            return;
        }
        for message in tables().take_diagnostics() {
            self.extend_frame_stream(Record::Diagnostic(message));
        }
    }

    fn drain_warnings(&mut self) {
        for message in tables().warnings_since(self.warning_mark) {
            self.warning_mark = self.warning_mark.saturating_add(1);
            self.record(Record::Warning(message));
        }
        for message in tables().blockers_since(self.blocker_mark) {
            self.blocker_mark = self.blocker_mark.saturating_add(1);
            self.record(Record::ReplayBlocker(message));
        }
    }
    pub(crate) fn extend_frame_stream(&mut self, record: Record) {
        Self::push_into(&mut self.frames, record, "frame");
    }

    pub(crate) fn extend_frame_stream_batch(&mut self, records: Vec<Record>) {
        if records.is_empty() || !crate::layer::state::tables().capturing() {
            return;
        }
        let outcome = records
            .into_iter()
            .try_fold(Vec::new(), |mut batch, record| {
                let id = record.chunk_id();
                let payload = record
                    .encode()
                    .map_err(|error| format!("frame record {id} could not be encoded: {error}"))?;
                batch.push(godray_format::Record::new(id, record.category(), payload));
                Ok::<_, String>(batch)
            });
        let outcome = outcome.and_then(|batch| {
            self.frames
                .push_batch(&[batch])
                .map_err(|error| format!("frame record batch could not be stored: {error}"))
        });
        if let Err(message) = outcome {
            crate::layer::state::capture_fault(message);
        }
    }

    fn finish(&mut self, counters: (u64, u64, u64)) -> Option<(u64, Result<PathBuf, String>)> {
        crate::layer::state::audit_external_semaphores();
        if tables().capture_faulted() {
            self.request = None;
            self.capture_id = None;
            tables().abort_content();
            self.release_capture_state();
            return None;
        }
        if self.frame_open {
            self.drain_diagnostics();
            self.extend_frame_stream(Record::FrameEnd(self.frame_index));
        }
        self.drain_warnings();
        self.drain_diagnostics();
        self.record_micromap_prestate();
        self.record_acceleration_prestate();
        self.flush_objects();
        let layouts: Vec<ImageLayout> = tables()
            .resources_read()
            .iter()
            .filter_map(|(id, entry)| match entry {
                ResourceEntry::Image { layouts, .. } => {
                    let ranges = layouts.ranges();
                    (!ranges.is_empty()).then_some(ImageLayout { image: *id, ranges })
                }
                _ => None,
            })
            .collect();
        for layout in layouts {
            self.record(Record::ImageLayout(layout));
        }
        let (content_snapshots, readback_bytes, content_nanos) = counters;
        let (copied_bytes, copy_full_bytes) = crate::layer::state::copy_metering();
        let watch = crate::layer::writerproof::totals();
        let overhead = godray_model::vulkan::CaptureOverhead {
            session_nanos: self.session_nanos(),
            record_commands: tables()
                .overhead_record_commands
                .load(std::sync::atomic::Ordering::Relaxed),
            record_nanos: tables()
                .overhead_record_nanos
                .load(std::sync::atomic::Ordering::Relaxed),
            content_snapshots: content_snapshots as u32,
            readback_bytes,
            copied_bytes,
            copy_full_bytes,
            stitch_bytes: crate::layer::state::stitch_metering(),
            content_nanos,
            drain_nanos: tables()
                .overhead_drain_nanos
                .load(std::sync::atomic::Ordering::Relaxed),
            gate_nanos: tables()
                .overhead_gate_nanos
                .load(std::sync::atomic::Ordering::Relaxed),
            join_nanos: tables()
                .overhead_join_nanos
                .load(std::sync::atomic::Ordering::Relaxed),
            finalize_nanos: tables()
                .overhead_finalize_nanos
                .load(std::sync::atomic::Ordering::Relaxed),
            watch_scans: watch.scans,
            watch_fast_pages: watch.fast_pages,
            watch_slow_pages: watch.slow_pages,
            watch_fast_bytes: watch.fast_bytes,
            watch_slow_bytes: watch.slow_bytes,
            watch_nanos: watch.nanos,
        };
        let content_stats = std::mem::take(&mut self.content_stats);
        for (frame, stats) in content_stats {
            self.record(Record::ContentStats { frame, stats });
        }
        self.record(Record::CaptureOverhead(overhead));
        tables().finish_capture();
        let capture_id = self.capture_id.take();
        let result = match crate::layer::state::detach_capture(self) {
            Ok(Some(payload)) => {
                if tables().capture_faulted() {
                    Err("capture failed with a device fault".to_owned())
                } else {
                    crate::layer::finalize::submit(payload)
                }
            }
            Ok(None) => Err("capture ended without an output path".to_owned()),
            Err(error) => Err(format!("capture could not be detached: {error}")),
        };
        self.request = None;
        capture_id.map(|id| (id, result))
    }

    pub fn dispose_faulted(&mut self) {
        if !tables().capture_faulted() {
            return;
        }
        if self.request.is_none() && self.capture_id.is_none() {
            return;
        }
        self.request = None;
        self.capture_id = None;
        self.release_capture_state();
    }

    pub fn object_keep_set(&self) -> HashSet<ObjectId> {
        let mut keep = self.baseline_objects.clone();
        keep.extend(self.frame.iter());
        keep.extend(self.host_written.iter().copied());
        keep.extend(Self::bda_targets());
        keep.extend(crate::layer::state::discovered_targets());
        keep.extend(tables().pending_read().keys().copied());
        keep.extend(self.content_resources.iter().copied());
        keep.extend(crate::layer::state::host_descriptor_resources());
        keep.extend(crate::layer::state::optical_flow_resources());
        {
            let sets = tables()
                .descriptor_sets
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for state in sets.values() {
                for binding in state.bindings.iter() {
                    match &binding.content {
                        DescriptorContent::Buffer { buffer, .. }
                        | DescriptorContent::TexelBufferRange { buffer, .. }
                        | DescriptorContent::DeviceAddress { buffer, .. } => {
                            keep.insert(*buffer);
                        }
                        DescriptorContent::Image { view, sampler, .. } => {
                            keep.insert(*view);
                            if let Some(sampler) = sampler {
                                keep.insert(*sampler);
                            }
                        }
                        DescriptorContent::TexelBuffer { view }
                        | DescriptorContent::Tensor { view } => {
                            keep.insert(*view);
                        }
                        DescriptorContent::AccelerationStructure {
                            acceleration_structure,
                        } => {
                            keep.insert(*acceleration_structure);
                        }
                        DescriptorContent::Unused | DescriptorContent::InlineUniform { .. } => {}
                    }
                }
            }
        }
        let mut extra = BTreeSet::new();
        crate::layer::state::acceleration_inputs(&mut extra);
        crate::layer::state::micromap_inputs(&mut extra);
        keep.extend(extra);
        crate::layer::state::object_closure(&mut keep);
        keep
    }

    pub fn rearm_session(&mut self) {
        tables().set_request(None);
        self.request = None;
        self.capture_id = None;
        self.frame_submitted = false;
        self.frames = self.frames.fork();
        self.last_frames = self.last_frames.fork();
        self.frame_open = false;
        self.frame_index = 1;
        self.present_count = 0;
        self.presented_image = None;
        self.sequence = 0;
        self.boundary_taken = false;
        self.warning_mark = 0;
        self.blocker_mark = 0;
        self.frame_recordings.clear();
        self.last_frame_recordings.clear();
        self.submitted_recordings.clear();
        self.last_submitted_recordings.clear();
        self.last_referenced.clear();
        self.frame.clear();
        self.frame_queries.clear();
        self.clock_devices.clear();
        self.session_start = std::time::Instant::now();
        self.overhead = godray_model::vulkan::CaptureOverhead::default();
        self.sparse_seed_done = false;
        self.indirect2_declared.clear();
        self.acceleration_declared.clear();
        self.indirect_blocked.clear();
        self.host_written.clear();
        self.acquired_semaphores.clear();
        self.frame_used_resources.clear();
        self.frame_waited_semaphores.clear();
        self.content_stats.clear();
        self.content_resources.clear();
        self.baseline_objects.clear();
        crate::layer::state::clear_descriptor_resolve_cache();
        crate::layer::state::clear_optical_flow_resources();
        crate::layer::state::clear_dirty_queues();
        tables().referenced.clear();
        crate::layer::state::prune_object_history();
        tables().clear_capture_messages();
        tables().serialized_host_spans_write().clear();
        crate::layer::hostpointer::clear();
        {
            let recordings = tables().recordings_read();
            for entry in recordings.values() {
                let mut buffer = crate::layer::state::lock_recording(entry);
                buffer.submitted = false;
                buffer.referenced = false;
            }
        }
        self.retain_recordings();
        let live: std::collections::HashSet<ObjectId> = {
            let pending = tables().pending_write();
            let mut graph = tables()
                .object_graph
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut live: std::collections::HashSet<ObjectId> = pending.keys().copied().collect();
            live.extend(graph.retired.keys().copied());
            for entry in graph.retired.values_mut() {
                entry.written = false;
            }
            live
        };
        {
            let mut pending = tables().pending_write();
            for entry in pending.values_mut() {
                entry.written = false;
            }
        }
        tables().reset_capture_objects(&live);
        tables()
            .descriptor_sequences
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.descriptor_buffer_sequences.clear();
        for write in tables().host_descriptor_baseline() {
            tables().push_setup_record(Record::HostDescriptor(write));
        }
        for event in tables().border_color_baseline() {
            tables().push_setup_record(Record::HostBorderColor(event));
        }
    }

    pub fn release_capture_state(&mut self) {
        tables().abort_content();
        self.frames = self.frames.fork();
        self.last_frames = self.last_frames.fork();
        tables().reset_object_spools();
        tables().recordings_write().clear();
        crate::layer::state::clear_descriptor_resolve_cache();
        crate::layer::state::clear_host_descriptor_resources();
        crate::layer::state::clear_optical_flow_resources();
        tables()
            .optical_flow_sessions
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.frame_recordings.clear();
        self.last_frame_recordings.clear();
        self.submitted_recordings.clear();
        self.last_submitted_recordings.clear();
        tables().referenced.clear();
        self.last_referenced.clear();
        self.frame.clear();
        self.frame_queries.clear();
        tables().pending_write().clear();
        crate::layer::state::clear_object_graph();
        tables().resources_write().clear();
        tables().handles().clear();
        *tables().addresses_write() = crate::layer::state::AddressTable::default();
        tables()
            .descriptor_sets
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        tables()
            .descriptor_sequences
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.descriptor_buffer_sequences.clear();
        tables()
            .framebuffer_images
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        tables()
            .render_pass_final_layouts
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        tables()
            .swapchains
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        tables()
            .linear_memory
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.presented_image = None;
        crate::layer::state::clear_dirty_queues();
        *tables().memory_maps_write() = crate::layer::state::MemoryMapTable::default();
        tables().serialized_host_spans_write().clear();
        self.indirect2_declared.clear();
        self.acceleration_declared.clear();
        self.indirect_blocked.clear();
        self.acquired_semaphores.clear();
        self.frame_used_resources.clear();
        self.frame_waited_semaphores.clear();
        self.content_stats.clear();
        self.content_resources.clear();
        crate::layer::hostpointer::clear();
        crate::layer::state::reset_external_semaphores();
        crate::layer::state::reset_external_memory_handles();
    }
}

pub(crate) fn collect_geometry_resources(
    geometry: &godray_model::vulkan::BuildGeometry,
    used: &mut Vec<ObjectId>,
) {
    use godray_model::vulkan::BuildGeometry;
    match geometry {
        BuildGeometry::Triangles {
            vertex,
            index,
            transform,
            micromap,
            ..
        } => {
            for slice in [Some(*vertex), *index, *transform].into_iter().flatten() {
                if !slice.buffer.is_none() {
                    used.push(slice.buffer);
                }
            }
            if let Some(micromap) = micromap {
                if !micromap.micromap.is_none() {
                    used.push(micromap.micromap);
                }
                if let Some(index) = micromap.index_buffer
                    && !index.buffer.is_none()
                {
                    used.push(index.buffer);
                }
            }
        }
        BuildGeometry::Aabbs { aabbs, .. } => {
            if !aabbs.buffer.is_none() {
                used.push(aabbs.buffer);
            }
        }
        BuildGeometry::Instances { instances, .. } => {
            if !instances.buffer.is_none() {
                used.push(instances.buffer);
            }
        }
        BuildGeometry::Micromap {
            data,
            triangle_array,
            ..
        } => {
            for slice in [data, triangle_array] {
                if !slice.buffer.is_none() {
                    used.push(slice.buffer);
                }
            }
        }
        BuildGeometry::Spheres {
            vertex,
            radius,
            index,
            ..
        } => {
            for slice in [Some(*vertex), Some(*radius), *index].into_iter().flatten() {
                if !slice.buffer.is_none() {
                    used.push(slice.buffer);
                }
            }
        }
        BuildGeometry::LinearSweptSpheres {
            vertex,
            radius,
            index,
            ..
        } => {
            for slice in [Some(*vertex), Some(*radius), *index].into_iter().flatten() {
                if !slice.buffer.is_none() {
                    used.push(slice.buffer);
                }
            }
        }
        BuildGeometry::DenseGeometryFormatTriangles {
            compressed_data, ..
        } => {
            if !compressed_data.buffer.is_none() {
                used.push(compressed_data.buffer);
            }
        }
    }
}

fn image_aspects(
    format: godray_image::PixelFormat,
) -> Vec<(godray_image::ImageAspect, godray_image::AspectLayout)> {
    godray_image::ImageAspect::ALL
        .into_iter()
        .filter_map(|aspect| format.aspect_layout(aspect).map(|layout| (aspect, layout)))
        .collect()
}

fn resource_content_bytes(entry: &ResourceEntry) -> Option<u64> {
    match entry {
        ResourceEntry::Buffer { size, .. } => Some(*size),
        ResourceEntry::Image {
            pixel_format,
            extent,
            mip_levels,
            array_layers,
            samples,
            ..
        } => {
            let format = (*pixel_format)?;
            let mut bytes = 0u64;
            for aspect in godray_image::ImageAspect::ALL {
                if let Some(layout) = format.aspect_layout(aspect) {
                    bytes = bytes.saturating_add(layout.size_of_extent(
                        *extent,
                        *mip_levels,
                        *array_layers,
                    ));
                }
            }
            Some(bytes.saturating_mul(u64::from((*samples).max(1))))
        }
        _ => None,
    }
}

pub fn begin_recording_shared(
    command_buffer: vk::CommandBuffer,
    begin: Option<&vk::CommandBufferBeginInfo<'_>>,
) {
    if !tables().capturing() {
        return;
    }
    let handle = command_buffer.as_raw() as usize;
    let registered = {
        let buffers = tables().command_buffers_read();
        buffers.get(&handle).map(|data| (data.id, data.level))
    };
    let Some((id, level)) = registered else {
        crate::layer::state::warning_now("capture began an unknown command buffer".to_owned());
        return;
    };
    if id.is_none() {
        return;
    }
    let recording = tables()
        .recording_sequence
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        .checked_add(1)
        .expect("godray recording ids exhausted");
    let device_mask = begin.and_then(|begin| {
        let pointer = unsafe {
            crate::layer::ffi::chain_find::<vk::DeviceGroupCommandBufferBeginInfo<'_>>(
                begin.p_next,
                vk::StructureType::DEVICE_GROUP_COMMAND_BUFFER_BEGIN_INFO.as_raw(),
            )
        }?;
        Some(unsafe { (*pointer).device_mask })
    });
    let begin = begin.map(|begin| RecordingBegin {
        usage: begin.flags.as_raw(),
        device_mask,
        inheritance: (!begin.p_inheritance_info.is_null()).then(|| {
            let inheritance = unsafe { &*begin.p_inheritance_info };
            RecordingInheritance {
                render_pass: if inheritance.render_pass.as_raw() == 0 {
                    ObjectId::NONE
                } else {
                    crate::layer::state::object_id_of(
                        ObjectKind::RenderPass,
                        inheritance.render_pass.as_raw() as usize,
                    )
                },
                subpass: inheritance.subpass,
                framebuffer: if inheritance.framebuffer.as_raw() == 0 {
                    ObjectId::NONE
                } else {
                    crate::layer::state::object_id_of(
                        ObjectKind::Framebuffer,
                        inheritance.framebuffer.as_raw() as usize,
                    )
                },
                occlusion_query: inheritance.occlusion_query_enable != 0,
                query_flags: inheritance.query_flags.as_raw(),
                pipeline_statistics: inheritance.pipeline_statistics.as_raw(),
                rendering: rendering_inheritance(inheritance.p_next),
                tile_shading: crate::layer::translate::tile_shading(inheritance.p_next),
                custom_resolve: crate::layer::translate::custom_resolve(inheritance.p_next),
                attachment_location: crate::layer::translate::rendering_attachment_location(
                    inheritance.p_next,
                ),
                input_attachment_index: crate::layer::translate::rendering_input_attachment_index(
                    inheritance.p_next,
                ),
            }
        }),
    });
    let begin = begin.unwrap_or_default();
    let colors = begin
        .inheritance
        .as_ref()
        .map(|inheritance| {
            if !inheritance.render_pass.is_none() {
                ColorState::RenderPass {
                    render_pass: inheritance.render_pass,
                    subpass: inheritance.subpass,
                }
            } else {
                match &inheritance.rendering {
                    Some(rendering) => {
                        ColorState::InheritedFormats(rendering.color_formats.clone())
                    }
                    None => ColorState::Absent,
                }
            }
        })
        .unwrap_or(ColorState::Absent);
    let mut stream = ChunkSpool::new(&tables().spool);
    let record = Record::CommandBuffer {
        id,
        recording,
        level,
        begin: begin.clone(),
    };
    let outcome = record
        .encode()
        .map_err(|error| format!("command buffer record {recording} could not be encoded: {error}"))
        .and_then(|payload| {
            stream
                .push(record.chunk_id(), record.category(), &payload)
                .map_err(|error| {
                    format!("command buffer record {recording} could not be stored: {error}")
                })
        });
    if let Err(message) = outcome {
        crate::layer::state::capture_fault(message);
    }
    let entry = Arc::new(Mutex::new(RecordingBuffer {
        recording,
        stream,
        block: godray_model::CommandBlockEncoder::with_capacity(
            recording,
            godray_model::COMMAND_BLOCK_TARGET_BYTES,
        ),
        sink: tables().blockpipe.sink(recording),
        commands: 0,
        stack_batch: Vec::with_capacity(crate::layer::state::STACK_BATCH_COMMANDS),
        stack_batch_start: 0,
        stack_batches: Vec::new(),
        state: crate::layer::state::RecordingState::new(colors),
        submitted: false,
        superseded: false,
        referenced: false,
        scan_cache: None,
        query_mirror: std::collections::BTreeMap::new(),
    }));
    tables().recordings_write().insert(recording, entry.clone());
    let victim = {
        let mut write = tables().command_buffers_write();
        let victim = write.get(&handle).map(|data| data.recording).unwrap_or(0);
        if let Some(data) = write.get_mut(&handle) {
            data.recording = recording;
            data.descriptor_buffers.clear();
            data.entry = Some(entry);
            data.epoch.invalidate();
        }
        victim
    };
    crate::layer::state::supersede_recording(victim);
}

pub fn reset_recording_shared(command_buffer: vk::CommandBuffer) {
    let handle = command_buffer.as_raw() as usize;
    let recording = {
        let mut write = tables().command_buffers_write();
        let recording = write.get(&handle).map(|data| data.recording).unwrap_or(0);
        if let Some(data) = write.get_mut(&handle) {
            data.recording = 0;
            data.descriptor_buffers.clear();
            data.entry = None;
            data.epoch.invalidate();
        }
        recording
    };
    crate::layer::state::supersede_recording(recording);
    let mut layer = crate::layer::state::layer();
    if layer.references_recording(recording) {
        layer.retain_recordings();
    }
}

pub fn free_command_buffer_shared(command_buffer: vk::CommandBuffer) {
    let handle = command_buffer.as_raw() as usize;
    let victim = {
        let mut write = tables().command_buffers_write();
        let victim = write.get(&handle).map(|data| data.recording).unwrap_or(0);
        if let Some(data) = write.get(&handle) {
            data.epoch.invalidate();
        }
        write.remove(&handle);
        victim
    };
    crate::layer::state::supersede_recording(victim);
}

pub fn recording_of_shared(command_buffer: vk::CommandBuffer) -> Option<Recording> {
    tables()
        .command_buffers_read()
        .get(&(command_buffer.as_raw() as usize))
        .filter(|data| data.recording != 0)
        .map(|data| Recording {
            buffer: data.id,
            recording: data.recording,
        })
}

pub fn set_descriptor_buffers_shared(
    command_buffer: vk::CommandBuffer,
    buffers: Vec<godray_model::vulkan::DescriptorBufferBinding>,
) {
    if let Some(data) = tables()
        .command_buffers_write()
        .get_mut(&(command_buffer.as_raw() as usize))
    {
        data.descriptor_buffers = buffers;
    }
}

pub fn command_buffer_descriptor_buffers_shared(
    command_buffer: vk::CommandBuffer,
) -> Vec<godray_model::vulkan::DescriptorBufferBinding> {
    tables()
        .command_buffers_read()
        .get(&(command_buffer.as_raw() as usize))
        .map(|data| data.descriptor_buffers.clone())
        .unwrap_or_default()
}

pub fn image_of_view_shared(view: ObjectId) -> Option<ObjectId> {
    match tables().resources_read().get(&view) {
        Some(ResourceEntry::View { image }) => Some(*image),
        _ => None,
    }
}

pub fn buffer_of_view_shared(view: ObjectId) -> Option<ObjectId> {
    match tables().resources_read().get(&view) {
        Some(ResourceEntry::BufferView { buffer }) => Some(*buffer),
        _ => None,
    }
}

pub(crate) fn buffer_host_read(id: ObjectId) -> Option<(vk::DeviceMemory, u64)> {
    let object = crate::layer::state::object_clone_of(id)?;
    let Object::Buffer(buffer) = object else {
        return None;
    };
    let binding = buffer.memory;
    let memory = binding.memory?;
    let end = binding.offset.saturating_add(binding.size);
    let overlaps = tables()
        .host_write_ranges_read()
        .intersects(memory, binding.offset, end);
    if !overlaps {
        return None;
    }
    let device_written = crate::layer::writerproof::write_overlaps(memory, binding.offset, end)
        .iter()
        .any(|(_, _, writer)| *writer != crate::layer::writerproof::OverlapWriter::Host);
    if device_written {
        return None;
    }
    let handle = tables().handles().handle(memory)?;
    Some((vk::DeviceMemory::from_raw(handle as u64), binding.offset))
}

pub(crate) fn buffer_request(id: ObjectId) -> Option<crate::layer::readback::BufferRequest> {
    let (size, readable) = match tables().resources_read().get(&id) {
        Some(ResourceEntry::Buffer { size, readable, .. }) => (*size, *readable),
        _ => return None,
    };
    if !readable || size == 0 {
        return None;
    }
    let handle = tables().handles().handle(id)?;
    Some(crate::layer::readback::BufferRequest {
        id,
        buffer: vk::Buffer::from_raw(handle as u64),
        size,
        host_read: buffer_host_read(id),
    })
}
