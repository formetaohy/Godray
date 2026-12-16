use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use lampas_core::{CallStack, ObjectAllocator, ObjectId};
use lampas_model::metal as md;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;

use crate::file;

pub const CAPTURE_ACTIVE_ENV: &str = "LAMPAS_CAPTURE";
pub const CAPTURE_PATH_ENV: &str = "LAMPAS_CAPTURE_PATH";
pub const CAPTURE_FRAME_ENV: &str = "LAMPAS_CAPTURE_FRAME";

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
    Library,
    Function,
    RenderPipeline,
    ComputePipeline,
    DepthStencilState,
    Sampler,
    ArgumentTable,
}

#[derive(Clone, Debug, Default)]
pub struct ArgumentTableRuntime {
    pub buffers: BTreeMap<u32, md::ArgumentBufferBinding>,
    pub textures: BTreeMap<u32, Option<ObjectId>>,
    pub samplers: BTreeMap<u32, Option<ObjectId>>,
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

#[derive(Clone, Debug, Default)]
pub struct FrameCapture {
    pub frame: u32,
    pub commands: Vec<md::Command>,
    pub command_stacks: Vec<u32>,
    pub indirect_commands: BTreeMap<ObjectId, Vec<Vec<md::IndirectCommand>>>,
    pub present_texture: Option<ObjectId>,
    pub resources: Vec<(ObjectId, md::ResourceKind, usize)>,
    pub resource_ids: BTreeSet<ObjectId>,
    pub start_contents: BTreeMap<ObjectId, Vec<u8>>,
}

pub struct Capturer {
    pub path: Option<PathBuf>,
    pub first_frame: u32,
    pub last_frame: u32,
    pub live: bool,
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
    pub frames_presented: u32,
    pub device_ptr: usize,
    pub completed: bool,
    pub blockers_seen: BTreeSet<String>,
    pub failure: Option<String>,
    pub retained: Vec<RetainedObject>,
    pub stacks: BTreeMap<CallStack, u32>,
    pub argument_table_runtime: BTreeMap<ObjectId, ArgumentTableRuntime>,
    pub mtl4_bindings: BTreeMap<usize, Mtl4EncoderBindings>,
    pub snapshot_queue: usize,
}

fn parse_frame_range(value: &str) -> Option<(u32, u32)> {
    let parse = |text: &str| text.trim().parse::<u32>().ok();
    if let Some((start, end)) = value.split_once("..") {
        let start = parse(start)?;
        let end = parse(end)?;
        if start == 0 || end < start {
            return None;
        }
        return Some((start, end));
    }
    let frame = parse(value)?;
    if frame == 0 {
        return None;
    }
    Some((frame, frame))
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
        let live = lampas_control::control_directory().is_some();
        if live {
            let _ = lampas_control::global();
        }
        let path = if live {
            None
        } else {
            match std::env::var_os(CAPTURE_PATH_ENV) {
                Some(value) if !value.is_empty() => Some(PathBuf::from(value)),
                _ => {
                    return Err((
                        None,
                        "Metal capture is active but LAMPAS_CAPTURE_PATH is not set".to_owned(),
                    ));
                }
            }
        };
        let (first_frame, last_frame) = if live {
            (u32::MAX, 0)
        } else {
            match std::env::var(CAPTURE_FRAME_ENV) {
                Ok(value) if !value.is_empty() => parse_frame_range(&value).ok_or_else(|| {
                    (
                        path.clone(),
                        format!("invalid capture frame range {value:?}"),
                    )
                })?,
                _ => (1, 1),
            }
        };
        Ok(Some(Self {
            path,
            first_frame,
            last_frame,
            live,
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
            frames_presented: 0,
            device_ptr: 0,
            completed: false,
            blockers_seen: BTreeSet::new(),
            failure: None,
            retained: Vec::new(),
            stacks: BTreeMap::new(),
            argument_table_runtime: BTreeMap::new(),
            mtl4_bindings: BTreeMap::new(),
            snapshot_queue: 0,
        }))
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
        if self.completed || self.path.is_some() || !self.live {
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
            if self.live
                && let Some(control) = lampas_control::global()
            {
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
