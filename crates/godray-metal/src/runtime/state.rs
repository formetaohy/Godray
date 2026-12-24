use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use godray_core::{CallStack, ObjectAllocator, ObjectId};
use godray_model::ContentStage;
use godray_model::metal as md;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;

use crate::file;

pub const CAPTURE_ACTIVE_ENV: &str = "GODRAY_CAPTURE";

fn texture_content_spans(
    kind: &md::ResourceKind,
    baseline: &[u8],
    current: &[u8],
) -> Option<Vec<godray_model::ContentSpan>> {
    let ranges = crate::layout::content_ranges(kind)?;
    godray_model::diff_content_spans(baseline, current, &ranges)
}

pub struct RetainedObject(pub *mut AnyObject);

unsafe impl Send for RetainedObject {}

impl Drop for RetainedObject {
    fn drop(&mut self) {
        unsafe {
            let _ = Retained::from_raw(self.0);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    Buffer,
    Texture,
    IndirectCommandBuffer,
    AccelerationStructure,
    VisibleFunctionTable,
    IntersectionFunctionTable,
    FunctionHandle,
    Library,
    DynamicLibrary,
    Function,
    BinaryFunction,
    RenderPipeline,
    ComputePipeline,
    DepthStencilState,
    Sampler,
    ArgumentTable,
    Tensor,
    Heap,
    MachineLearningPipeline,
    TextureView,
    TextureViewPool,
    ResidencySet,
    Fence,
    Event,
}

#[derive(Clone, Debug, Default)]
pub struct ArgumentTableRuntime {
    pub buffers: BTreeMap<u32, md::ArgumentBufferBinding>,
    pub textures: BTreeMap<u32, Option<ObjectId>>,
    pub samplers: BTreeMap<u32, Option<ObjectId>>,
}

#[derive(Clone, Debug, Default)]
pub struct ResidencySetRuntime {
    pub resources: BTreeSet<ObjectId>,
    pub committed: bool,
    pub requested: bool,
    pub attached: bool,
}

impl ArgumentTableRuntime {
    pub fn snapshot(&self) -> md::ArgumentTableState {
        md::ArgumentTableState {
            buffers: self
                .buffers
                .iter()
                .map(|(index, binding)| (*index, *binding))
                .collect(),
            textures: self
                .textures
                .iter()
                .map(|(index, texture)| (*index, *texture))
                .collect(),
            samplers: self
                .samplers
                .iter()
                .map(|(index, sampler)| (*index, *sampler))
                .collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Mtl4EncoderBindings {
    pub render: [Option<ObjectId>; 5],
    pub compute: Option<ObjectId>,
    pub machine_learning: Option<ObjectId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndirectTarget {
    pub buffer: ObjectId,
    pub slot: u32,
    pub compute: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Pending {
    pub queue: usize,
    pub commands: Vec<md::Command>,
    pub command_stacks: Vec<u32>,
    pub present_texture: Option<ObjectId>,
}

#[derive(Clone, Debug)]
pub struct ContentBaseline {
    pub source: godray_model::ContentSource,
    pub generation: u64,
    pub bytes: u64,
    pub data: Arc<Vec<u8>>,
}

#[derive(Clone, Debug, Default)]
pub struct FrameCapture {
    pub frame: u32,
    pub commands: Vec<md::Command>,
    pub command_stacks: Vec<u32>,
    pub indirect_commands: BTreeMap<ObjectId, Vec<Vec<md::IndirectCommand>>>,
    pub gpu_timings: Vec<md::GpuTiming>,
    pub present_texture: Option<ObjectId>,
    pub resources: Vec<(ObjectId, md::ResourceKind, usize)>,
    pub resource_ids: BTreeSet<ObjectId>,
    pub function_tables: BTreeMap<ObjectId, md::FunctionTableState>,
    pub start_contents: BTreeMap<ObjectId, Vec<u8>>,
    pub start_reused: BTreeMap<ObjectId, ContentBaseline>,
    pub writes: BTreeSet<ObjectId>,
}

impl FrameCapture {
    pub fn has_start(&self, resource: ObjectId) -> bool {
        self.start_contents
            .get(&resource)
            .is_some_and(|data| !data.is_empty())
            || self.start_reused.contains_key(&resource)
    }

    pub fn reuses_start(&self, resource: ObjectId) -> bool {
        self.has_start(resource) && !self.writes.contains(&resource)
    }

    pub fn end_resources(&self) -> Vec<(ObjectId, md::ResourceKind, usize)> {
        self.resources
            .iter()
            .filter(|(resource, _, _)| !self.reuses_start(*resource))
            .cloned()
            .collect()
    }

    pub fn content_capture_stats(&self) -> godray_model::ContentCaptureStats {
        let mut stats = godray_model::ContentCaptureStats::default();
        for (resource, kind, _) in &self.resources {
            let bytes = self
                .start_contents
                .get(resource)
                .filter(|data| !data.is_empty())
                .map(|data| data.len() as u64)
                .or_else(|| self.start_reused.get(resource).map(|base| base.bytes));
            if let Some(bytes) = bytes {
                stats.captured = stats.captured.saturating_add(1);
                stats.captured_bytes = stats.captured_bytes.saturating_add(bytes);
                if self.start_reused.contains_key(resource) || !self.writes.contains(resource) {
                    stats.reused = stats.reused.saturating_add(1);
                    stats.reused_bytes = stats.reused_bytes.saturating_add(bytes);
                }
            } else if let Some(bytes) = super::snapshot::resource_content_bytes(kind) {
                stats.skipped = stats.skipped.saturating_add(1);
                stats.skipped_bytes = stats.skipped_bytes.saturating_add(bytes);
            }
        }
        stats
    }
}

pub struct Capturer {
    pub path: Option<PathBuf>,
    pub first_frame: u32,
    pub last_frame: u32,
    pub capture_id: Option<u64>,
    pub max_bytes: Option<u64>,
    pub records: Vec<md::Record>,
    pub next_ids: ObjectAllocator,
    pub objects: BTreeMap<usize, (ObjectId, ObjectKind)>,
    pub object_kinds: BTreeMap<ObjectId, ObjectKind>,
    pub resource_ptrs: BTreeMap<ObjectId, usize>,
    pub resource_kinds: BTreeMap<ObjectId, md::ResourceKind>,
    pub indirect_commands: BTreeMap<ObjectId, BTreeMap<u32, Vec<md::IndirectCommand>>>,
    pub indirect_targets: BTreeMap<usize, IndirectTarget>,
    pub pending: BTreeMap<usize, Pending>,
    pub frame_capture: Option<FrameCapture>,
    pub encoder_owner: BTreeMap<usize, usize>,
    pub encoder_tessellation_factor: BTreeMap<usize, (Option<ObjectId>, u64, u64)>,
    pub frames_presented: u32,
    pub device_ptr: usize,
    pub completed: bool,
    pub blockers_seen: BTreeSet<String>,
    pub failure: Option<String>,
    pub retained: Vec<RetainedObject>,
    pub stacks: BTreeMap<CallStack, u32>,
    pub raw_stacks: HashMap<godray_core::StackAddresses, u32>,
    pub argument_table_runtime: BTreeMap<ObjectId, ArgumentTableRuntime>,
    pub render_pipeline_descs: BTreeMap<ObjectId, md::RenderPipelineDesc>,
    pub compute_pipeline_descs: BTreeMap<ObjectId, md::ComputePipelineDesc>,
    pub machine_learning_pipelines: BTreeMap<ObjectId, md::MachineLearningPipelineDesc>,
    pub functions: BTreeMap<ObjectId, md::Function>,
    pub function_access: BTreeMap<ObjectId, Option<crate::access::ShaderAccess>>,
    pub library_records: BTreeMap<ObjectId, usize>,
    pub function_constants: BTreeMap<usize, Vec<md::FunctionConstant>>,
    pub pipeline_linking_registered: BTreeSet<ObjectId>,
    pub pipeline_specialization_registered: BTreeSet<ObjectId>,
    pub mtl4_bindings: BTreeMap<usize, Mtl4EncoderBindings>,
    pub function_table_states: BTreeMap<ObjectId, md::FunctionTableState>,
    pub snapshot_queue: usize,
    pub texture_view_pools: BTreeMap<ObjectId, md::TextureViewPoolDesc>,
    pub texture_view_slots: BTreeMap<(ObjectId, u32), ObjectId>,
    pub texture_view_descs: BTreeMap<ObjectId, md::TextureViewDesc>,
    pub texture_view_ids: BTreeMap<u64, ObjectId>,
    pub residency_sets: BTreeMap<ObjectId, ResidencySetRuntime>,
    pub content_generations: BTreeMap<ObjectId, u64>,
    pub content_baselines: BTreeMap<ObjectId, ContentBaseline>,
    pub queue_events: Vec<(md::Command, u32)>,
}

fn failure_path(destination: &Path) -> PathBuf {
    let mut path = destination.as_os_str().to_owned();
    path.push(".failure");
    PathBuf::from(path)
}

pub fn publish_failure(destination: &Path, message: &str) {
    let path = failure_path(destination);
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".part");
    let temporary = PathBuf::from(temporary);
    if std::fs::write(&temporary, message).is_ok() {
        let _ = std::fs::rename(&temporary, &path);
    }
}

impl Capturer {
    fn from_env() -> Result<Option<Self>, (Option<PathBuf>, String)> {
        if std::env::var_os(CAPTURE_ACTIVE_ENV).as_deref() != Some(std::ffi::OsStr::new("1")) {
            return Ok(None);
        }
        if godray_control::control_directory().is_none() {
            return Err((
                None,
                "Metal capture is active but GODRAY_CONTROL_DIR is not set".to_owned(),
            ));
        }
        let _ = godray_control::global();
        Ok(Some(Self {
            path: None,
            first_frame: u32::MAX,
            last_frame: 0,
            capture_id: None,
            max_bytes: None,
            records: Vec::new(),
            next_ids: ObjectAllocator::default(),
            objects: BTreeMap::new(),
            object_kinds: BTreeMap::new(),
            resource_ptrs: BTreeMap::new(),
            resource_kinds: BTreeMap::new(),
            indirect_commands: BTreeMap::new(),
            indirect_targets: BTreeMap::new(),
            pending: BTreeMap::new(),
            frame_capture: None,
            encoder_owner: BTreeMap::new(),
            encoder_tessellation_factor: BTreeMap::new(),
            frames_presented: 0,
            device_ptr: 0,
            completed: false,
            blockers_seen: BTreeSet::new(),
            failure: None,
            retained: Vec::new(),
            stacks: BTreeMap::new(),
            raw_stacks: HashMap::new(),
            argument_table_runtime: BTreeMap::new(),
            render_pipeline_descs: BTreeMap::new(),
            compute_pipeline_descs: BTreeMap::new(),
            machine_learning_pipelines: BTreeMap::new(),
            functions: BTreeMap::new(),
            function_access: BTreeMap::new(),
            library_records: BTreeMap::new(),
            function_constants: BTreeMap::new(),
            pipeline_linking_registered: BTreeSet::new(),
            pipeline_specialization_registered: BTreeSet::new(),
            mtl4_bindings: BTreeMap::new(),
            function_table_states: BTreeMap::new(),
            snapshot_queue: 0,
            texture_view_pools: BTreeMap::new(),
            texture_view_slots: BTreeMap::new(),
            texture_view_descs: BTreeMap::new(),
            texture_view_ids: BTreeMap::new(),
            residency_sets: BTreeMap::new(),
            content_generations: BTreeMap::new(),
            content_baselines: BTreeMap::new(),
            queue_events: Vec::new(),
        }))
    }

    pub fn bump_content_generation(&mut self, resource: ObjectId) {
        if resource.is_none() {
            return;
        }
        let entry = self.content_generations.entry(resource).or_insert(0);
        *entry = entry.saturating_add(1);
    }

    pub fn reusable_baseline(&self, resource: ObjectId) -> Option<ContentBaseline> {
        let baseline = self.content_baselines.get(&resource)?;
        (baseline.generation
            == self
                .content_generations
                .get(&resource)
                .copied()
                .unwrap_or(0))
        .then(|| baseline.clone())
    }

    fn push_content_reuse(
        &mut self,
        frame: u32,
        stage: ContentStage,
        resource: ObjectId,
        source: godray_model::ContentSource,
    ) {
        self.record(md::Record::ContentReuse(godray_model::ContentReuse {
            frame,
            stage,
            resource,
            source,
        }));
    }

    fn emit_content_parts(
        &mut self,
        frame: u32,
        stage: ContentStage,
        resource: ObjectId,
        source: godray_model::ContentSource,
        spans: &[godray_model::ContentSpan],
        data: &[u8],
    ) {
        let total = u64::try_from(data.len()).expect("captured content length fits in u64");
        for span in spans {
            if span.reused {
                self.record(md::Record::ContentPartReuse(
                    godray_model::ContentPartReuse {
                        frame,
                        stage,
                        resource,
                        offset: span.offset,
                        len: span.len,
                        total,
                        source,
                    },
                ));
            } else {
                let start = usize::try_from(span.offset).expect("content offset fits host");
                let len = usize::try_from(span.len).expect("content length fits host");
                self.record(md::Record::ContentPart {
                    frame,
                    stage,
                    resource,
                    offset: span.offset,
                    total,
                    data: data[start..start + len].to_vec(),
                });
            }
        }
    }

    pub fn emit_frame_content(
        &mut self,
        active: &mut FrameCapture,
        frame: u32,
        end_contents: &BTreeMap<ObjectId, Vec<u8>>,
    ) {
        let stats = active.content_capture_stats();
        let start_reused: Vec<(ObjectId, ContentBaseline)> = active
            .start_reused
            .iter()
            .map(|(resource, baseline)| (*resource, baseline.clone()))
            .collect();
        let mut start_reused_map: BTreeMap<ObjectId, ContentBaseline> =
            start_reused.iter().cloned().collect();
        let start_keys: Vec<ObjectId> = active.start_contents.keys().copied().collect();
        let mut start_full: BTreeMap<ObjectId, Arc<Vec<u8>>> = BTreeMap::new();
        for (resource, baseline) in &start_reused {
            self.push_content_reuse(frame, ContentStage::Start, *resource, baseline.source);
            start_full.insert(*resource, baseline.data.clone());
        }
        for resource in start_keys {
            let Some(data) = active.start_contents.get(&resource).cloned() else {
                continue;
            };
            if data.is_empty() {
                continue;
            }
            let previous = self.content_baselines.get(&resource).cloned();
            let kind = self.resource_kinds.get(&resource).cloned();
            let mut emitted = false;
            if let Some(baseline) = previous
                && let Some(kind) = kind.as_ref()
                && let Some(spans) = texture_content_spans(kind, &baseline.data, &data)
            {
                if spans.iter().all(|span| span.reused) {
                    self.push_content_reuse(frame, ContentStage::Start, resource, baseline.source);
                    start_full.insert(resource, baseline.data.clone());
                    start_reused_map.insert(resource, baseline);
                } else {
                    self.emit_content_parts(
                        frame,
                        ContentStage::Start,
                        resource,
                        baseline.source,
                        &spans,
                        &data,
                    );
                    start_full.insert(resource, Arc::new(data.clone()));
                }
                emitted = true;
            }
            if !emitted {
                let snapshot = Arc::new(data.clone());
                self.record(md::Record::Content {
                    frame,
                    stage: ContentStage::Start,
                    resource,
                    data,
                });
                start_full.insert(resource, snapshot);
            }
        }
        let reuses_start: Vec<ObjectId> = active
            .resources
            .iter()
            .map(|(resource, _, _)| *resource)
            .filter(|resource| active.reuses_start(*resource))
            .collect();
        for resource in &reuses_start {
            self.push_content_reuse(
                frame,
                ContentStage::End,
                *resource,
                godray_model::ContentSource::new(frame, ContentStage::Start),
            );
        }
        let mut end_reused_start: BTreeSet<ObjectId> = reuses_start.into_iter().collect();
        let end_keys: Vec<ObjectId> = end_contents.keys().copied().collect();
        for resource in end_keys {
            let Some(data) = end_contents.get(&resource).cloned() else {
                continue;
            };
            if data.is_empty() {
                continue;
            }
            let mut emitted = false;
            let mut reuses_start = false;
            let kind = self.resource_kinds.get(&resource).cloned();
            if let Some(start_bytes) = start_full.get(&resource)
                && let Some(kind) = kind.as_ref()
                && let Some(spans) = texture_content_spans(kind, start_bytes, &data)
            {
                if spans.iter().all(|span| span.reused) {
                    self.push_content_reuse(
                        frame,
                        ContentStage::End,
                        resource,
                        godray_model::ContentSource::new(frame, ContentStage::Start),
                    );
                    reuses_start = true;
                } else {
                    self.emit_content_parts(
                        frame,
                        ContentStage::End,
                        resource,
                        godray_model::ContentSource::new(frame, ContentStage::Start),
                        &spans,
                        &data,
                    );
                }
                emitted = true;
            }
            if reuses_start {
                end_reused_start.insert(resource);
                let generation = self
                    .content_generations
                    .get(&resource)
                    .copied()
                    .unwrap_or(0);
                if let Some(start_bytes) = start_full.get(&resource).cloned() {
                    self.content_baselines.insert(
                        resource,
                        ContentBaseline {
                            source: godray_model::ContentSource::new(frame, ContentStage::Start),
                            generation,
                            bytes: u64::try_from(start_bytes.len()).unwrap_or(u64::MAX),
                            data: start_bytes,
                        },
                    );
                } else if let Some(baseline) = start_reused_map.get(&resource) {
                    self.content_baselines.insert(
                        resource,
                        ContentBaseline {
                            source: baseline.source,
                            generation,
                            bytes: baseline.bytes,
                            data: baseline.data.clone(),
                        },
                    );
                }
            } else {
                if !emitted {
                    self.record(md::Record::Content {
                        frame,
                        stage: ContentStage::End,
                        resource,
                        data: data.clone(),
                    });
                }
                let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX);
                self.content_baselines.insert(
                    resource,
                    ContentBaseline {
                        source: godray_model::ContentSource::new(frame, ContentStage::End),
                        generation: self
                            .content_generations
                            .get(&resource)
                            .copied()
                            .unwrap_or(0),
                        bytes,
                        data: Arc::new(data),
                    },
                );
            }
        }
        let resources: Vec<(ObjectId, md::ResourceKind)> = active
            .resources
            .iter()
            .map(|(resource, kind, _)| (*resource, kind.clone()))
            .collect();
        for (resource, _) in resources {
            let end_present = end_contents
                .get(&resource)
                .is_some_and(|data| !data.is_empty());
            let generation = self
                .content_generations
                .get(&resource)
                .copied()
                .unwrap_or(0);
            if end_reused_start.contains(&resource) && !end_present {
                if let Some(data) = active
                    .start_contents
                    .get(&resource)
                    .filter(|data| !data.is_empty())
                {
                    let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX);
                    let snapshot = Arc::new(data.clone());
                    self.content_baselines.insert(
                        resource,
                        ContentBaseline {
                            source: godray_model::ContentSource::new(frame, ContentStage::Start),
                            generation,
                            bytes,
                            data: snapshot,
                        },
                    );
                } else if let Some(baseline) = start_reused_map.get(&resource) {
                    self.content_baselines.insert(
                        resource,
                        ContentBaseline {
                            source: baseline.source,
                            generation,
                            bytes: baseline.bytes,
                            data: baseline.data.clone(),
                        },
                    );
                }
            } else if end_present {
                if end_reused_start.contains(&resource)
                    && let Some(start_bytes) = start_full.get(&resource).cloned()
                {
                    self.content_baselines.insert(
                        resource,
                        ContentBaseline {
                            source: godray_model::ContentSource::new(frame, ContentStage::Start),
                            generation,
                            bytes: u64::try_from(start_bytes.len()).unwrap_or(u64::MAX),
                            data: start_bytes,
                        },
                    );
                }
            } else if active.writes.contains(&resource) {
                self.content_baselines.remove(&resource);
            }
        }
        self.record(md::Record::ContentStats { frame, stats });
        active.resource_ids.clear();
    }

    pub fn allocate(&mut self) -> ObjectId {
        self.next_ids.allocate()
    }

    pub fn record(&mut self, record: md::Record) {
        self.records.push(record);
    }

    pub fn capture_stack(&mut self) -> u32 {
        let addresses = godray_core::capture_addresses(0);
        if addresses.is_empty() {
            return 0;
        }
        if let Some(id) = self.raw_stacks.get(&addresses) {
            return *id;
        }
        let stack = godray_core::resolve_addresses(&addresses);
        if stack.is_empty() {
            self.raw_stacks.insert(addresses, 0);
            return 0;
        }
        let id = if let Some(id) = self.stacks.get(&stack) {
            *id
        } else {
            let id = self.stacks.len() as u32 + 1;
            self.stacks.insert(stack.clone(), id);
            self.record(md::Record::CallStack { id, stack });
            id
        };
        self.raw_stacks.insert(addresses, id);
        id
    }

    pub fn register_object(&mut self, pointer: usize, kind: ObjectKind) -> ObjectId {
        if let Some((id, existing)) = self.objects.get(&pointer)
            && *existing == kind
        {
            return *id;
        }
        let id = self.allocate();
        self.objects.insert(pointer, (id, kind));
        self.object_kinds.insert(id, kind);
        id
    }

    pub fn lookup(&self, pointer: usize, kind: ObjectKind) -> Option<ObjectId> {
        let (id, existing) = self.objects.get(&pointer)?;
        (*existing == kind).then_some(*id)
    }

    pub fn argument_table_state(&self, table: ObjectId) -> Option<md::ArgumentTableState> {
        self.argument_table_runtime
            .get(&table)
            .map(ArgumentTableRuntime::snapshot)
    }

    pub fn note_blocker(&mut self, message: impl Into<String>) {
        let message = message.into();
        if self.blockers_seen.insert(message.clone()) {
            self.records.push(md::Record::Blocker(message));
        }
    }

    pub fn poll_trigger(&mut self) {
        if self.completed || self.path.is_some() {
            return;
        }
        let Some(control) = godray_control::global() else {
            return;
        };
        if !control.has_pending() {
            return;
        }
        let Some(trigger) = control.try_claim(godray_control::TriggerApi::Metal) else {
            return;
        };
        let first = self
            .frames_presented
            .saturating_add(1)
            .checked_add(trigger.skip);
        let last = first.and_then(|first| first.checked_add(trigger.frames.saturating_sub(1)));
        let (Some(first), Some(last)) = (first, last) else {
            control.finish(trigger.id, Err("capture frame range overflowed".to_owned()));
            return;
        };
        self.path = Some(trigger.path.clone());
        self.first_frame = first;
        self.last_frame = last;
        self.capture_id = Some(trigger.id);
        self.max_bytes = trigger.max_bytes;
    }

    pub fn fail(&mut self, message: impl Into<String>) {
        if self.completed {
            return;
        }
        let message = message.into();
        if self.failure.is_none() {
            self.failure = Some(message.clone());
            if let Some(path) = &self.path {
                publish_failure(path, &message);
            }
            if let Some(control) = godray_control::global() {
                control.fail(message);
            }
        }
    }

    pub fn flush(&mut self) -> Result<(), String> {
        if self.completed {
            return Ok(());
        }
        let Some(path) = self.path.clone() else {
            let message = "Metal capture finished without an output path".to_owned();
            self.fail(message.clone());
            return Err(message);
        };
        let all = std::mem::take(&mut self.records);
        let (baseline, capture): (Vec<md::Record>, Vec<md::Record>) =
            all.into_iter().partition(persistent_record);
        let baseline = baseline
            .into_iter()
            .map(|record| match record {
                md::Record::Resource {
                    id,
                    created: _,
                    resource,
                } => md::Record::Resource {
                    id,
                    created: 1,
                    resource,
                },
                other => other,
            })
            .collect::<Vec<_>>();
        let mut records = baseline.clone();
        records.extend(capture);
        match file::write_limited(&path, &records, self.max_bytes) {
            Ok(_) => {
                self.records = baseline;
                self.path = None;
                self.first_frame = u32::MAX;
                self.last_frame = 0;
                self.max_bytes = None;
                self.frame_capture = None;
                self.frames_presented = 0;
                self.blockers_seen.clear();
                self.content_generations.clear();
                self.content_baselines.clear();
                self.queue_events.clear();
                self.failure = None;
                self.completed = false;
                if let Some(id) = self.capture_id.take()
                    && let Some(control) = godray_control::global()
                {
                    control.finish(id, Ok(path));
                }
                Ok(())
            }
            Err(error) => {
                let message = format!("cannot write Metal capture: {error}");
                self.fail(message.clone());
                Err(message)
            }
        }
    }
}

fn persistent_record(record: &md::Record) -> bool {
    matches!(
        record,
        md::Record::CaptureInfo(_)
            | md::Record::CaptureEnvironment(_)
            | md::Record::Device(_)
            | md::Record::Resource { .. }
            | md::Record::ObjectNamed { .. }
            | md::Record::Library { .. }
            | md::Record::DynamicLibrary { .. }
            | md::Record::Function { .. }
            | md::Record::FunctionDescriptor { .. }
            | md::Record::BinaryFunction { .. }
            | md::Record::PipelineLinking { .. }
            | md::Record::PipelineSpecialization { .. }
            | md::Record::RenderPipeline { .. }
            | md::Record::ComputePipeline { .. }
            | md::Record::DepthStencilState { .. }
            | md::Record::Sampler { .. }
            | md::Record::ArgumentTable { .. }
            | md::Record::CallStack { .. }
            | md::Record::ResourceStack { .. }
            | md::Record::FunctionHandle { .. }
            | md::Record::MachineLearningPipeline { .. }
            | md::Record::HeapPlacement { .. }
            | md::Record::TextureViewPool { .. }
            | md::Record::TextureView { .. }
            | md::Record::ResidencySet { .. }
            | md::Record::ResidencySetState { .. }
            | md::Record::ResidencySetQueueBinding { .. }
    )
}

static STATE: OnceLock<Option<Mutex<Capturer>>> = OnceLock::new();

pub fn state() -> Option<&'static Mutex<Capturer>> {
    STATE
        .get_or_init(|| match Capturer::from_env() {
            Ok(Some(capturer)) => Some(Mutex::new(capturer)),
            Ok(None) => None,
            Err((path, message)) => {
                if let Some(path) = path {
                    publish_failure(&path, &message);
                }
                None
            }
        })
        .as_ref()
}

pub fn observe(action: impl FnOnce(&mut Capturer)) {
    let Some(mutex) = state() else {
        return;
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut capturer = mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if capturer.completed || capturer.failure.is_some() {
            return;
        }
        action(&mut capturer);
    }));
    if result.is_err() {
        let mut capturer = mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        capturer.fail("Metal capture observer panicked");
    }
}

pub fn fail_all(message: &str) {
    if let Some(mutex) = state() {
        let mut capturer = mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        capturer.fail(message);
    }
}
