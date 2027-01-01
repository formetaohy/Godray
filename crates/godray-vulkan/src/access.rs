use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::frame::{Capture, EventKind, Frame};
use godray_core::ObjectId;
use godray_model::vulkan::Object;
use godray_shader::access_trace::{
    self, DynamicAccess, HEADER_BYTES, MAX_CAPACITY, RECORD_BYTES, StageAccess,
};
use godray_shader::reflect::ShaderStage;

use crate::error::Error;
use crate::instrument::{
    Instrumentation, InstrumentedModule, ModulePatch, ShaderObjectBinding, ShaderProbe,
    ShaderProbeBatch, ShaderProbeBinding, ShaderProbeWindow,
};
use crate::replay::{Boundary, Options, ProbeResult};
use crate::shader_probe::RAY_TRACING_BIND_POINT;

pub const DEFAULT_CAPACITY: u32 = 1 << 14;
const BATCH_BYTES: u64 = 64 << 20;

pub struct EventAccess {
    pub event: u32,
    pub pipeline: ObjectId,
    pub shader_object: bool,
    pub access: DynamicAccess,
    pub capacity: u32,
}

fn translate_addresses(
    access: &mut DynamicAccess,
    capture: &Capture,
    replay_buffers: &[(ObjectId, u64, u64)],
) {
    for stage in &mut access.stages {
        let records = std::mem::take(&mut stage.addresses);
        let mut by_buffer: std::collections::BTreeMap<
            ObjectId,
            Vec<godray_shader::access_trace::AddressAccess>,
        > = std::collections::BTreeMap::new();
        let mut unmatched = Vec::new();
        for mut entry in records {
            let location = replay_buffers.iter().find_map(|&(buffer, base, size)| {
                (entry.address >= base && entry.address < base.saturating_add(size))
                    .then_some((buffer, entry.address - base))
            });
            let Some((buffer, offset)) = location else {
                unmatched.push(entry);
                continue;
            };
            let Some(captured) = capture.buffer_addresses.get(&buffer).copied() else {
                unmatched.push(entry);
                continue;
            };
            entry.address = captured.saturating_add(offset);
            by_buffer.entry(buffer).or_default().push(entry);
        }
        let mut addresses = unmatched;
        for entries in by_buffer.into_values() {
            addresses.extend(coalesce_addresses(entries));
        }
        addresses.sort_by_key(|entry| (entry.address, entry.size));
        stage.addresses = addresses;
    }
}

fn coalesce_addresses(
    mut entries: Vec<godray_shader::access_trace::AddressAccess>,
) -> Vec<godray_shader::access_trace::AddressAccess> {
    entries.sort_by_key(|entry| (entry.address, entry.size));
    let mut merged: Vec<godray_shader::access_trace::AddressAccess> = Vec::new();
    for entry in entries {
        if entry.size == 0 {
            merged.push(entry);
            continue;
        }
        let end = entry.address.saturating_add(entry.size);
        if let Some(last) = merged.last_mut()
            && last.size != 0
        {
            let last_end = last.address.saturating_add(last.size);
            if entry.address <= last_end {
                last.size = last_end.max(end).saturating_sub(last.address);
                last.access.read |= entry.access.read;
                last.access.write |= entry.access.write;
                continue;
            }
        }
        merged.push(entry);
    }
    merged
}

pub fn probe(
    capture: &Capture,
    frame: u32,
    event_id: u32,
    validate: bool,
    capacity: u32,
) -> Result<ProbeResult<EventAccess>, Error> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::UnsupportedCapture(format!(
            "shader access trace capacity {capacity} is outside 1..={MAX_CAPACITY}"
        )));
    }
    let model = Frame::build(capture, frame)?;
    let index = model
        .events
        .iter()
        .position(|event| event.id.raw() == event_id)
        .ok_or(Error::MissingEvent(event_id))?;
    let event = &model.events[index];
    if !matches!(event.kind, EventKind::Draw | EventKind::Dispatch) {
        return Err(Error::UnsupportedCommand(
            "shader access trace of a non draw or dispatch event",
        ));
    }
    let (target_id, shader_object, stages): (ObjectId, bool, Vec<(u32, ObjectId, ModulePatch)>) =
        if let Some(pipeline_id) = event.pipeline {
            let object_entry = capture
                .objects
                .get(pipeline_id)
                .ok_or(Error::MissingObject(pipeline_id.raw()))?;
            let stages = match &object_entry.object {
                Object::GraphicsPipeline(pipeline) => pipeline
                    .stages
                    .iter()
                    .map(|stage| (stage.stage, stage.module, ModulePatch::Stage))
                    .collect(),
                Object::ComputePipeline(pipeline) => vec![(
                    pipeline.stage.stage,
                    pipeline.stage.module,
                    ModulePatch::Stage,
                )],
                Object::RayTracingPipeline(pipeline) => {
                    let layout = crate::frame::raytracing::layout(capture, pipeline)
                        .map_err(|error| Error::UnsupportedCapture(error.to_string()))?;
                    crate::shader_probe::ray_tracing_message_stages(
                        pipeline_id,
                        &layout,
                        None,
                        None,
                    )?
                    .into_iter()
                    .map(|entry| (entry.stage_flag, entry.module, entry.patch))
                    .collect()
                }
                _ => {
                    return Err(Error::UnsupportedCapture(format!(
                        "pipeline {} cannot run shader access tracing",
                        pipeline_id.raw()
                    )));
                }
            };
            (pipeline_id, false, stages)
        } else {
            let state = event.state.as_ref().ok_or_else(|| {
                Error::UnsupportedCapture(format!("event {event_id} has no captured state"))
            })?;
            let mut stages = Vec::new();
            for (flags, id) in &state.shader_objects {
                if *flags == 0 {
                    continue;
                }
                if flags.count_ones() != 1 {
                    return Err(Error::UnsupportedCapture(format!(
                        "shader object {} binding combines stage flags {flags:#x}, which shader access tracing cannot map",
                        id.raw()
                    )));
                }
                stages.push((*flags, *id, ModulePatch::Stage));
            }
            let Some(target_id) = stages.first().map(|(_, id, _)| *id) else {
                return Err(Error::UnsupportedCapture(format!(
                    "event {event_id} has no pipeline or shader object bound"
                )));
            };
            (target_id, true, stages)
        };
    let end = event.command_end;
    let start = model.events[..index]
        .iter()
        .map(|event| event.command_end)
        .max()
        .unwrap_or(0)
        .min(end);
    let command = event.command.ok_or_else(|| {
        Error::UnsupportedCapture(format!(
            "event {event_id} does not map to a recorded command"
        ))
    })?;
    let alternate = ObjectId::from_raw(0x7fff_4000 + target_id.raw());
    let bind_point = if shader_object {
        0
    } else {
        match capture.objects.get(target_id).map(|entry| &entry.object) {
            Some(Object::ComputePipeline(_)) => 1,
            Some(Object::RayTracingPipeline(_)) => RAY_TRACING_BIND_POINT,
            _ => 0,
        }
    };
    let mut instrumented_stages = Vec::new();
    let mut modules = Vec::new();
    for (flag, module_id, patch) in stages {
        let Some(module_stage) = ShaderStage::from_vulkan_flag(flag) else {
            return Err(Error::UnsupportedCapture(format!(
                "shader object or pipeline {} has shader stage flag {flag:#x}, which has no shader access mapping",
                module_id.raw()
            )));
        };
        let code = if shader_object {
            let Some(Object::ShaderObject(shader)) =
                capture.objects.get(module_id).map(|entry| &entry.object)
            else {
                return Err(Error::MissingObject(module_id.raw()));
            };
            if shader.stage != 0 && shader.stage & flag == 0 {
                return Err(Error::UnsupportedCapture(format!(
                    "shader object {} was created for stage flags {:#x}, not {}",
                    module_id.raw(),
                    shader.stage,
                    module_stage.name()
                )));
            }
            crate::shader_probe::shader_object_code(capture, module_id)?
        } else {
            crate::shader_probe::shader_code(capture, module_id)?
        };
        if !instrumented_stages.contains(&module_stage) {
            instrumented_stages.push(module_stage);
        }
        let instrumented =
            access_trace::instrument(&code, module_stage, None, capacity).map_err(|error| {
                Error::UnsupportedCapture(format!("shader access trace instrumentation: {error}"))
            })?;
        if instrumented.sites == 0 {
            continue;
        }
        let dummy_module = ObjectId::from_raw(0x7fff_6000 + modules.len() as u32);
        let destination = if shader_object {
            ObjectId::from_raw(0x7fff_4000 + module_id.raw())
        } else {
            alternate
        };
        modules.push(InstrumentedModule {
            pipeline: if shader_object { module_id } else { target_id },
            destination,
            stage: flag,
            module: dummy_module,
            original: module_id,
            spirv: instrumented.spirv,
            spec_id: instrumented.spec_id,
            patch,
            offset: 0,
            tag: None,
        });
    }
    let mut access = DynamicAccess::default();
    let mut validation = validate.then(Default::default);
    if !modules.is_empty() {
        if start == end {
            return Err(Error::UnsupportedCommand(
                "shader access trace of an event whose commands the frame model does not cover",
            ));
        }
        let binding = if shader_object {
            let mut seen = std::collections::BTreeSet::new();
            let mut bindings = Vec::new();
            for module in &modules {
                for (original, alternate, stage) in crate::shader_probe::shader_object_alternates(
                    capture,
                    module.original,
                    0x7fff_4000,
                )? {
                    if seen.insert(original) {
                        bindings.push(ShaderObjectBinding {
                            original,
                            alternate,
                            stage,
                        });
                    }
                }
            }
            ShaderProbeBinding::ShaderObjects(bindings)
        } else {
            ShaderProbeBinding::Pipeline {
                original: target_id,
                alternate,
                bind_point,
            }
        };
        let instrumentation = crate::instrument::Instrumentation {
            modules,
            size: u64::from(HEADER_BYTES) + u64::from(capacity) * u64::from(RECORD_BYTES),
            mesh_output: None,
            task_output: None,
            slots: 0,
            prefixes: Vec::new(),
            fill: Some(0),
            prefill: Vec::new(),
        };
        let probe = ShaderProbe {
            binding,
            start,
            end,
            command,
            instrumentation,
        };
        let options = Options {
            compare: false,
            validate,
            profile: false,
            profile_counters: false,
            boundary: Some(Boundary {
                event: event_id,
                depth: event.depth,
                resource: None,
                probe: None,
            }),
            target: None,
            frame: Some(frame),
            variant: None,
            overrides: Default::default(),
            state: Default::default(),
            image_compare: None,
        };
        let (output, replay_buffers) =
            crate::replay::execute_probed_with_addresses(capture, &options, &probe)?;
        validation = output.validation;
        access = access_trace::decode_records(&output.value, capacity).map_err(|error| {
            Error::UnsupportedCapture(format!("shader access trace decoding: {error}"))
        })?;
        translate_addresses(&mut access, capture, &replay_buffers);
    }
    for stage in instrumented_stages {
        if access.stage(stage).is_none() {
            access.stages.push(StageAccess {
                stage,
                bindings: Vec::new(),
                heaps: Vec::new(),
                addresses: Vec::new(),
                unresolved: false,
                truncated: access.truncated,
            });
        }
    }
    access.stages.sort_by_key(|entry| entry.stage.vulkan_flag());
    Ok(ProbeResult {
        value: EventAccess {
            event: event_id,
            pipeline: target_id,
            shader_object,
            access,
            capacity,
        },
        validation,
    })
}

fn probe_options(event_id: u32, depth: u32, frame: u32, validate: bool) -> Options {
    Options {
        compare: false,
        validate,
        profile: false,
        profile_counters: false,
        boundary: Some(Boundary {
            event: event_id,
            depth,
            resource: None,
            probe: None,
        }),
        target: None,
        frame: Some(frame),
        variant: None,
        overrides: Default::default(),
        state: Default::default(),
        image_compare: None,
    }
}

fn finish_stages(mut access: DynamicAccess, stages: &[ShaderStage]) -> DynamicAccess {
    let truncated = access.truncated;
    for stage in stages {
        if access.stage(*stage).is_none() {
            access.stages.push(StageAccess {
                stage: *stage,
                bindings: Vec::new(),
                heaps: Vec::new(),
                addresses: Vec::new(),
                unresolved: false,
                truncated,
            });
        }
    }
    access.stages.sort_by_key(|entry| entry.stage.vulkan_flag());
    access
}

struct IdAllocator {
    used: BTreeSet<ObjectId>,
    next: u32,
}

impl IdAllocator {
    fn new(capture: &Capture) -> Self {
        Self {
            used: capture.objects.iter().map(|entry| entry.id).collect(),
            next: 0x7f00_0000,
        }
    }

    fn allocate(&mut self) -> ObjectId {
        loop {
            let id = ObjectId::from_raw(self.next);
            self.next = self.next.wrapping_add(1);
            if self.next == 0 {
                self.next = 0x7f00_0000;
            }
            if id.raw() != 0 && self.used.insert(id) {
                return id;
            }
        }
    }

    fn allocate_delta(&mut self, members: &[ObjectId]) -> Result<u32, Error> {
        let mut delta = 0x2000_0000u32;
        loop {
            let mut destinations = Vec::with_capacity(members.len());
            let mut fits = true;
            for member in members {
                let destination = ObjectId::from_raw(delta.wrapping_add(member.raw()));
                if destination.raw() == 0
                    || self.used.contains(&destination)
                    || destinations.contains(&destination)
                {
                    fits = false;
                    break;
                }
                destinations.push(destination);
            }
            if fits {
                self.used.extend(destinations);
                return Ok(delta);
            }
            delta = delta.wrapping_add(1);
            if delta == 0 {
                return Err(Error::UnsupportedCapture(
                    "shader object access trace alternate ids are exhausted".to_owned(),
                ));
            }
        }
    }
}

type AccessStageSpec = (u32, ObjectId, ModulePatch);

fn resolve_batch_stages(
    capture: &Capture,
    event: &crate::frame::Event,
    event_id: u32,
) -> Result<(ObjectId, bool, Vec<AccessStageSpec>), Error> {
    if let Some(pipeline_id) = event.pipeline {
        let entry = capture
            .objects
            .get(pipeline_id)
            .ok_or(Error::MissingObject(pipeline_id.raw()))?;
        let stages = match &entry.object {
            Object::GraphicsPipeline(pipeline) => pipeline
                .stages
                .iter()
                .map(|stage| (stage.stage, stage.module, ModulePatch::Stage))
                .collect(),
            Object::ComputePipeline(pipeline) => vec![(
                pipeline.stage.stage,
                pipeline.stage.module,
                ModulePatch::Stage,
            )],
            _ => {
                return Err(Error::UnsupportedCapture(format!(
                    "pipeline {} cannot run batched shader access tracing",
                    pipeline_id.raw()
                )));
            }
        };
        return Ok((pipeline_id, false, stages));
    }
    let state = event.state.as_ref().ok_or_else(|| {
        Error::UnsupportedCapture(format!("event {event_id} has no captured state"))
    })?;
    let mut stages = Vec::new();
    for (flags, id) in &state.shader_objects {
        if *flags == 0 {
            continue;
        }
        if flags.count_ones() != 1 {
            return Err(Error::UnsupportedCapture(format!(
                "shader object {} binding combines stage flags {flags:#x}, which shader access tracing cannot map",
                id.raw()
            )));
        }
        stages.push((*flags, *id, ModulePatch::Stage));
    }
    let Some(target_id) = stages.first().map(|(_, id, _)| *id) else {
        return Err(Error::UnsupportedCapture(format!(
            "event {event_id} has no pipeline or shader object bound"
        )));
    };
    Ok((target_id, true, stages))
}

enum CachedStage {
    Empty,
    Probed {
        module: ObjectId,
        spirv: Vec<u32>,
        spec_id: u32,
    },
}

struct PlannedProbeStage {
    flag: u32,
    module_id: ObjectId,
    module: ObjectId,
    spirv: Vec<u32>,
    spec_id: u32,
    patch: ModulePatch,
    pipeline: ObjectId,
    destination: ObjectId,
}

struct PlannedEvent {
    event: u32,
    depth: u32,
    start: u32,
    end: u32,
    binding: PlannedBinding,
    stages: Vec<PlannedProbeStage>,
    stage_kinds: Vec<ShaderStage>,
}

enum PlannedBinding {
    Pipeline {
        original: ObjectId,
        alternate: ObjectId,
        bind_point: u32,
    },
    ShaderObjects(Vec<ShaderObjectBinding>),
}

impl PlannedBinding {
    fn probe_binding(&self) -> ShaderProbeBinding {
        match self {
            Self::Pipeline {
                original,
                alternate,
                bind_point,
            } => ShaderProbeBinding::Pipeline {
                original: *original,
                alternate: *alternate,
                bind_point: *bind_point,
            },
            Self::ShaderObjects(bindings) => ShaderProbeBinding::ShaderObjects(bindings.clone()),
        }
    }
}

pub fn probe_frame(
    capture: &Capture,
    frame: u32,
    model: &Frame,
    validate: bool,
    capacity: u32,
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    probe_frame_selected(capture, frame, model, None, validate, capacity)
}

pub fn probe_frame_events(
    capture: &Capture,
    frame: u32,
    model: &Frame,
    events: &[u32],
    validate: bool,
    capacity: u32,
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    let selection: BTreeSet<u32> = events.iter().copied().collect();
    probe_frame_selected(capture, frame, model, Some(&selection), validate, capacity)
}

fn probe_frame_selected(
    capture: &Capture,
    frame: u32,
    model: &Frame,
    selection: Option<&BTreeSet<u32>>,
    validate: bool,
    capacity: u32,
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::UnsupportedCapture(format!(
            "shader access trace capacity {capacity} is outside 1..={MAX_CAPACITY}"
        )));
    }
    let mut results = BTreeMap::new();
    let mut fallback = Vec::new();
    let mut planned = Vec::new();
    let mut cache: HashMap<(ObjectId, u32), CachedStage> = HashMap::new();
    let mut allocator = IdAllocator::new(capture);
    for (index, event) in model.events.iter().enumerate() {
        if !matches!(event.kind, EventKind::Draw | EventKind::Dispatch) {
            continue;
        }
        let event_id = event.id.raw();
        if let Some(selected) = selection
            && !selected.contains(&event_id)
        {
            continue;
        }
        let end = event.command_end;
        let start = model.events[..index]
            .iter()
            .map(|candidate| candidate.command_end)
            .max()
            .unwrap_or(0)
            .min(end);
        let resolved = match resolve_batch_stages(capture, event, event_id) {
            Ok(resolved) => resolved,
            Err(_) => {
                fallback.push(event_id);
                continue;
            }
        };
        let (target_id, shader_object, stages) = resolved;
        let mut stage_kinds = Vec::new();
        let mut planned_stages = Vec::new();
        let mut failed = false;
        for (flag, module_id, patch) in stages {
            let Some(stage) = ShaderStage::from_vulkan_flag(flag) else {
                failed = true;
                break;
            };
            if !stage_kinds.contains(&stage) {
                stage_kinds.push(stage);
            }
            let code = if shader_object {
                let Some(Object::ShaderObject(shader)) =
                    capture.objects.get(module_id).map(|entry| &entry.object)
                else {
                    failed = true;
                    break;
                };
                if shader.stage != 0 && shader.stage & flag == 0 {
                    failed = true;
                    break;
                }
                match crate::shader_probe::shader_object_code(capture, module_id) {
                    Ok(code) => code,
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            } else {
                match crate::shader_probe::shader_code(capture, module_id) {
                    Ok(code) => code,
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            };
            let key = (module_id, flag);
            if let Some(cached) = cache.get(&key) {
                if let CachedStage::Probed {
                    module,
                    spirv,
                    spec_id,
                } = cached
                {
                    planned_stages.push((
                        stage,
                        flag,
                        module_id,
                        patch,
                        *module,
                        spirv.clone(),
                        *spec_id,
                    ));
                }
                continue;
            }
            let instrumented = match access_trace::instrument(&code, stage, None, capacity) {
                Ok(instrumented) => instrumented,
                Err(_) => {
                    failed = true;
                    break;
                }
            };
            let cached = if instrumented.sites == 0 {
                CachedStage::Empty
            } else {
                let module = allocator.allocate();
                CachedStage::Probed {
                    module,
                    spirv: instrumented.spirv,
                    spec_id: instrumented.spec_id,
                }
            };
            if let CachedStage::Probed {
                module,
                spirv,
                spec_id,
            } = &cached
            {
                planned_stages.push((
                    stage,
                    flag,
                    module_id,
                    patch,
                    *module,
                    spirv.clone(),
                    *spec_id,
                ));
            }
            cache.insert(key, cached);
        }
        if failed {
            fallback.push(event_id);
            continue;
        }
        if planned_stages.is_empty() {
            results.insert(
                event_id,
                finish_stages(DynamicAccess::default(), &stage_kinds),
            );
            continue;
        }
        if start == end {
            fallback.push(event_id);
            continue;
        }
        let (binding, stage_plans) = if shader_object {
            let mut members: BTreeMap<ObjectId, u32> = BTreeMap::new();
            let mut failed = false;
            for (_, _, module_id, ..) in &planned_stages {
                match crate::shader_probe::shader_object_alternates(capture, *module_id, 0) {
                    Ok(entries) => {
                        for (original, _, stage) in entries {
                            members.insert(original, stage);
                        }
                    }
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
            if failed {
                fallback.push(event_id);
                continue;
            }
            let member_ids: Vec<ObjectId> = members.keys().copied().collect();
            let delta = match allocator.allocate_delta(&member_ids) {
                Ok(delta) => delta,
                Err(_) => {
                    fallback.push(event_id);
                    continue;
                }
            };
            let bindings: Vec<ShaderObjectBinding> = members
                .iter()
                .map(|(original, stage)| ShaderObjectBinding {
                    original: *original,
                    alternate: ObjectId::from_raw(delta.wrapping_add(original.raw())),
                    stage: *stage,
                })
                .collect();
            if planned_stages
                .iter()
                .any(|(_, _, module_id, ..)| !members.contains_key(module_id))
            {
                fallback.push(event_id);
                continue;
            }
            let delta_for = delta;
            let binding = PlannedBinding::ShaderObjects(bindings);
            let stage_plans: Vec<PlannedProbeStage> = planned_stages
                .into_iter()
                .map(
                    |(_, flag, module_id, patch, module, spirv, spec_id)| PlannedProbeStage {
                        flag,
                        module_id,
                        module,
                        spirv,
                        spec_id,
                        patch,
                        pipeline: module_id,
                        destination: ObjectId::from_raw(delta_for.wrapping_add(module_id.raw())),
                    },
                )
                .collect();
            (binding, stage_plans)
        } else {
            let bind_point = match capture.objects.get(target_id).map(|entry| &entry.object) {
                Some(Object::ComputePipeline(_)) => 1,
                _ => 0,
            };
            let alternate = allocator.allocate();
            let binding = PlannedBinding::Pipeline {
                original: target_id,
                alternate,
                bind_point,
            };
            let stage_plans: Vec<PlannedProbeStage> = planned_stages
                .into_iter()
                .map(
                    |(_, flag, module_id, patch, module, spirv, spec_id)| PlannedProbeStage {
                        flag,
                        module_id,
                        module,
                        spirv,
                        spec_id,
                        patch,
                        pipeline: target_id,
                        destination: alternate,
                    },
                )
                .collect();
            (binding, stage_plans)
        };
        planned.push(PlannedEvent {
            event: event_id,
            depth: event.depth,
            start,
            end,
            binding,
            stages: stage_plans,
            stage_kinds,
        });
    }
    planned.sort_by_key(|entry| entry.event);
    let slice_bytes = u64::from(HEADER_BYTES) + u64::from(capacity) * u64::from(RECORD_BYTES);
    let per_chunk = usize::try_from((BATCH_BYTES / slice_bytes).max(1)).unwrap_or(usize::MAX);
    for chunk in planned.chunks(per_chunk) {
        let mut windows = Vec::with_capacity(chunk.len());
        let mut modules = Vec::new();
        for (index, entry) in chunk.iter().enumerate() {
            let offset = index as u64 * slice_bytes;
            windows.push(ShaderProbeWindow {
                binding: entry.binding.probe_binding(),
                start: entry.start,
                end: entry.end,
                push_constant: None,
            });
            for stage in &entry.stages {
                modules.push(InstrumentedModule {
                    pipeline: stage.pipeline,
                    destination: stage.destination,
                    stage: stage.flag,
                    module: stage.module,
                    original: stage.module_id,
                    spirv: stage.spirv.clone(),
                    spec_id: stage.spec_id,
                    patch: stage.patch,
                    offset,
                    tag: None,
                });
            }
        }
        let last = chunk
            .last()
            .expect("shader access trace chunk is not empty");
        let probe = ShaderProbeBatch {
            windows,
            instrumentation: Instrumentation {
                modules,
                size: slice_bytes * chunk.len() as u64,
                mesh_output: None,
                task_output: None,
                slots: 0,
                prefixes: Vec::new(),
                fill: Some(0),
                prefill: Vec::new(),
            },
            log_capacity: None,
        };
        let options = probe_options(last.event, last.depth, frame, validate);
        let (output, replay_buffers) =
            crate::replay::execute_probed_batch_with_addresses(capture, &options, &probe, model)?;
        for (index, entry) in chunk.iter().enumerate() {
            let offset = index * slice_bytes as usize;
            let slice = output
                .value
                .get(offset..offset + slice_bytes as usize)
                .ok_or_else(|| {
                    Error::UnsupportedCapture(
                        "shader access trace batch output is truncated".to_owned(),
                    )
                })?;
            let mut access = access_trace::decode_records(slice, capacity).map_err(|error| {
                Error::UnsupportedCapture(format!("shader access trace decoding: {error}"))
            })?;
            translate_addresses(&mut access, capture, &replay_buffers);
            results.insert(entry.event, finish_stages(access, &entry.stage_kinds));
        }
    }
    for event in fallback {
        let result = probe(capture, frame, event, validate, capacity)?;
        results.insert(event, result.value.access);
    }
    Ok(results)
}
