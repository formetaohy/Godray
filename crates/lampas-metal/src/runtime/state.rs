use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use lampas_core::{CallStack, ObjectAllocator, ObjectId};
use lampas_model::metal as md;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;

use crate::file;

pub const CAPTURE_ACTIVE_ENV: &str = "LAMPAS_CAPTURE";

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

#[derive(Clone)]
pub struct ContentBaseline {
    pub source: lampas_model::ContentSource,
    pub generation: u64,
    pub bytes: u64,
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

    pub fn content_capture_stats(&self) -> lampas_model::ContentCaptureStats {
        let mut stats = lampas_model::ContentCaptureStats::default();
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
        if lampas_control::control_directory().is_none() {
            return Err((
                None,
                "Metal capture is active but LAMPAS_CONTROL_DIR is not set".to_owned(),
            ));
        }
        let _ = lampas_control::global();
        Ok(Some(Self {
            path: None,
            first_frame: u32::MAX,
            last_frame: 0,
            capture_id: None,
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
        for (resource, data) in &active.start_contents {
            if !data.is_empty() {
                self.record(md::Record::Content {
                    frame,
                    stage: ContentStage::Start,
                    resource: *resource,
                    data: data.clone(),
                });
            }
        }
        for (resource, baseline) in &start_reused {
            self.record(md::Record::ContentReuse(lampas_model::ContentReuse {
                frame,
                stage: ContentStage::Start,
                resource: *resource,
                source: baseline.source,
            }));
        }
        let reuses_start: Vec<ObjectId> = active
            .resources
            .iter()
            .map(|(resource, _, _)| *resource)
            .filter(|resource| active.reuses_start(*resource))
            .collect();
        for resource in reuses_start {
            self.record(md::Record::ContentReuse(lampas_model::ContentReuse {
                frame,
                stage: ContentStage::End,
                resource,
                source: lampas_model::ContentSource::new(frame, ContentStage::Start),
            }));
        }
        for (resource, data) in end_contents {
            if !data.is_empty() {
                self.record(md::Record::Content {
                    frame,
                    stage: ContentStage::End,
                    resource: *resource,
                    data: data.clone(),
                });
            }
        }
        let resources: Vec<ObjectId> = active
            .resources
            .iter()
            .map(|(resource, _, _)| *resource)
            .collect();
        for resource in resources {
            if let Some(data) = end_contents.get(&resource).filter(|data| !data.is_empty()) {
                let bytes = data.len() as u64;
                self.content_baselines.insert(
                    resource,
                    ContentBaseline {
                        source: lampas_model::ContentSource::new(frame, ContentStage::End),
                        generation: self
                            .content_generations
                            .get(&resource)
                            .copied()
                            .unwrap_or(0),
                        bytes,
                    },
                );
            } else if active.reuses_start(resource) {
                if let Some(data) = active
                    .start_contents
                    .get(&resource)
                    .filter(|data| !data.is_empty())
                {
                    let bytes = data.len() as u64;
                    self.content_baselines.insert(
                        resource,
                        ContentBaseline {
                            source: lampas_model::ContentSource::new(frame, ContentStage::Start),
                            generation: self
                                .content_generations
                                .get(&resource)
                                .copied()
                                .unwrap_or(0),
                            bytes,
                        },
                    );
                } else if let Some(baseline) = active.start_reused.get(&resource) {
                    self.content_baselines.insert(resource, baseline.clone());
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
        let stack = lampas_core::capture(0);
        if stack.is_empty() {
            return 0;
        }
        if let Some(id) = self.stacks.get(&stack) {
            return *id;
        }
        let id = self.stacks.len() as u32 + 1;
        self.stacks.insert(stack.clone(), id);
        self.record(md::Record::CallStack { id, stack });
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
        let Some(control) = lampas_control::global() else {
            return;
        };
        if !control.has_pending() {
            return;
        }
        let Some(trigger) = control.try_claim() else {
            return;
        };
        let first = self.frames_presented.saturating_add(1);
        let Some(last) = first.checked_add(trigger.frames.saturating_sub(1)) else {
            control.finish(trigger.id, Err("capture frame range overflowed".to_owned()));
            return;
        };
        self.path = Some(trigger.path.clone());
        self.first_frame = first;
        self.last_frame = last;
        self.capture_id = Some(trigger.id);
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
            if let Some(control) = lampas_control::global() {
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
        let records = std::mem::take(&mut self.records);
        match file::write(&path, &records) {
            Ok(_) => {
                self.completed = true;
                if let Some(id) = self.capture_id.take()
                    && let Some(control) = lampas_control::global()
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
