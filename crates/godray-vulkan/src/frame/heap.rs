use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use godray_core::ObjectId;
use godray_model::vulkan::{
    Content, ContentStage, DescriptorKind, MappingSource, Object, ResourceDescriptor, SbtRegion,
    ShaderMapping, Specialization,
};
use godray_shader::HeapBinding as ReflectedHeapBinding;
use godray_shader::access::{
    AccessSet, BindingAccess as ShaderBindingAccess, BindingClass, ElementAccess,
};
use godray_shader::{ArrayShape, Binding, BindingKind, HeapKind, Reflection, WriteMode};

use crate::frame::access::{self, AccessDetail};
use crate::frame::capture::{Capture, FrameOp};
use crate::frame::graph::{
    COMPUTE_BIND_POINT, DrawState, GRAPHICS_BIND_POINT, RAY_TRACING_BIND_POINT, ResourceAccess,
    ResourceEdge, SUBPASS_SHADING_BIND_POINT,
};
use crate::frame::span::ResourceSpan;

const RESOURCE_TYPE_SAMPLER: u32 = 0x1;
const RESOURCE_TYPE_SAMPLED_IMAGE: u32 = 0x2;
const RESOURCE_TYPE_READ_ONLY_IMAGE: u32 = 0x4;
const RESOURCE_TYPE_READ_WRITE_IMAGE: u32 = 0x8;
const RESOURCE_TYPE_COMBINED_SAMPLED_IMAGE: u32 = 0x10;
const RESOURCE_TYPE_UNIFORM_BUFFER: u32 = 0x20;
const RESOURCE_TYPE_READ_ONLY_STORAGE_BUFFER: u32 = 0x40;
const RESOURCE_TYPE_READ_WRITE_STORAGE_BUFFER: u32 = 0x80;
const RESOURCE_TYPE_ACCELERATION_STRUCTURE: u32 = 0x100;

const RAYGEN_STAGE: u32 = 0x100;
const ANY_HIT_STAGE: u32 = 0x200;
const CLOSEST_HIT_STAGE: u32 = 0x400;
const MISS_STAGE: u32 = 0x800;
const INTERSECTION_STAGE: u32 = 0x1000;
const CALLABLE_STAGE: u32 = 0x2000;

const ARRAY_ENUMERATION_LIMIT: u32 = 4096;
const SPIRV_CODE_TYPE: u32 = 1;

#[derive(Clone, Copy, Debug)]
pub struct HeapBinding {
    pub buffer: ObjectId,
    pub offset: u64,
    pub size: u64,
    pub reserved_offset: u64,
    pub reserved_size: u64,
}

#[derive(Clone, Debug)]
pub struct PushDataRange {
    pub bank: u32,
    pub offset: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct HeapState {
    pub resource_heap: Option<HeapBinding>,
    pub sampler_heap: Option<HeapBinding>,
    pub push_data: Vec<PushDataRange>,
}

impl HeapState {
    pub fn bind_resource_heap(&mut self, binding: HeapBinding) {
        self.resource_heap = Some(binding);
    }

    pub fn bind_sampler_heap(&mut self, binding: HeapBinding) {
        self.sampler_heap = Some(binding);
    }

    pub fn invalidate_heaps(&mut self) {
        self.resource_heap = None;
        self.sampler_heap = None;
    }

    pub fn push_data(&mut self, bank: u32, offset: u32, data: &[u8]) {
        let end = u64::from(offset) + data.len() as u64;
        let mut replaced = Vec::with_capacity(self.push_data.len() + 1);
        for existing in self.push_data.drain(..) {
            if existing.bank != bank {
                replaced.push(existing);
                continue;
            }
            let start = u64::from(existing.offset);
            let stop = start + existing.data.len() as u64;
            if stop <= u64::from(offset) || start >= end {
                replaced.push(existing);
                continue;
            }
            if start < u64::from(offset) {
                let keep = usize::try_from(u64::from(offset) - start).unwrap_or(0);
                replaced.push(PushDataRange {
                    bank,
                    offset: existing.offset,
                    data: existing.data[..keep].to_vec(),
                });
            }
            if stop > end {
                let skip = usize::try_from(end - start).unwrap_or(0);
                replaced.push(PushDataRange {
                    bank,
                    offset: u32::try_from(end).unwrap_or(u32::MAX),
                    data: existing.data[skip..].to_vec(),
                });
            }
        }
        replaced.push(PushDataRange {
            bank,
            offset,
            data: data.to_vec(),
        });
        replaced.sort_by_key(|range| (range.bank, range.offset));
        self.push_data = replaced;
    }

    pub fn invalidate_push_data(&mut self) {
        self.push_data.clear();
    }

    pub fn invalidate_push_data_bank(&mut self, bank: u32) {
        self.push_data.retain(|range| range.bank != bank);
    }

    pub fn read_bytes(&self, bank: u32, offset: u32, length: u32) -> Option<Vec<u8>> {
        let mut bytes = Vec::with_capacity(length as usize);
        for index in 0..length {
            let position = offset.checked_add(index)?;
            let range = self.push_data.iter().find(|range| {
                range.bank == bank
                    && position >= range.offset
                    && position < range.offset.saturating_add(range.data.len() as u32)
            })?;
            bytes.push(range.data[(position - range.offset) as usize]);
        }
        Some(bytes)
    }

    fn read_u32(&self, bank: u32, offset: u32) -> Option<u32> {
        let bytes = self.read_bytes(bank, offset, 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    }

    fn read_u64(&self, bank: u32, offset: u32) -> Option<u64> {
        let bytes = self.read_bytes(bank, offset, 8)?;
        Some(u64::from_le_bytes(bytes.try_into().ok()?))
    }
}

#[derive(Clone)]
pub(crate) struct DescriptorRecord {
    range_size: u64,
    resource: ResourceDescriptor,
}

struct HostDescriptorRecord {
    sequence: u64,
    memory: ObjectId,
    offset: u64,
    record: DescriptorRecord,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AddressPatch {
    pub buffer: ObjectId,
    pub offset: u64,
}

struct SbtRecord {
    buffer: ObjectId,
    data_offset: u64,
    data_length: u64,
}

struct Stage<'a> {
    stage_flags: u32,
    entry_point: &'a str,
    module: ObjectId,
    object: bool,
    mappings: &'a [ShaderMapping],
    specialization: &'a Specialization,
    device: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BindingUse {
    Sampler,
    Sampled,
    InputAttachment,
    AccelerationStructure,
    Uniform,
    StorageRead,
    StorageAtomicWrite,
    StorageWriteOnly,
    StorageWrite,
}

impl BindingUse {
    fn of(kind: BindingKind, mode: WriteMode) -> Self {
        match kind {
            BindingKind::Sampler { .. } => Self::Sampler,
            BindingKind::SampledImage { .. } => Self::Sampled,
            BindingKind::InputAttachment => Self::InputAttachment,
            BindingKind::AccelerationStructure => Self::AccelerationStructure,
            BindingKind::UniformBuffer => Self::Uniform,
            BindingKind::StorageBuffer { read_only: true }
            | BindingKind::StorageImage { read_only: true }
            | BindingKind::Tensor { read_only: true } => Self::StorageRead,
            BindingKind::StorageBuffer { read_only: false }
            | BindingKind::StorageImage { read_only: false }
            | BindingKind::Tensor { read_only: false } => match mode {
                WriteMode::AtomicCommutative => Self::StorageAtomicWrite,
                WriteMode::General => Self::StorageWrite,
            },
        }
    }

    fn merge(self, other: Self) -> Self {
        use BindingUse::{
            AccelerationStructure, InputAttachment, Sampled, Sampler, StorageAtomicWrite,
            StorageRead, StorageWrite, StorageWriteOnly, Uniform,
        };
        match (self, other) {
            (StorageWrite, _) | (_, StorageWrite) => StorageWrite,
            (StorageAtomicWrite, StorageAtomicWrite) => StorageAtomicWrite,
            (StorageAtomicWrite, StorageWriteOnly) | (StorageWriteOnly, StorageAtomicWrite) => {
                StorageWriteOnly
            }
            (StorageAtomicWrite, _) | (_, StorageAtomicWrite) => StorageWrite,
            (StorageWriteOnly, StorageWriteOnly) => StorageWriteOnly,
            (StorageWriteOnly, StorageRead) | (StorageRead, StorageWriteOnly) => StorageWrite,
            (StorageWriteOnly, _) | (_, StorageWriteOnly) => StorageWriteOnly,
            (StorageRead, _) | (_, StorageRead) => StorageRead,
            (Uniform, _) | (_, Uniform) => Uniform,
            (AccelerationStructure, _) | (_, AccelerationStructure) => AccelerationStructure,
            (InputAttachment, _) | (_, InputAttachment) => InputAttachment,
            (Sampled, _) | (_, Sampled) => Sampled,
            (Sampler, _) => Sampler,
        }
    }
}

fn binding_class(kind: BindingKind) -> Option<BindingClass> {
    Some(match kind {
        BindingKind::UniformBuffer => BindingClass::ConstantBuffer,
        BindingKind::StorageBuffer { read_only: false }
        | BindingKind::StorageImage { read_only: false }
        | BindingKind::Tensor { read_only: false } => BindingClass::UnorderedAccess,
        BindingKind::StorageBuffer { read_only: true }
        | BindingKind::StorageImage { read_only: true }
        | BindingKind::SampledImage { .. }
        | BindingKind::InputAttachment
        | BindingKind::AccelerationStructure
        | BindingKind::Tensor { read_only: true } => BindingClass::ShaderResource,
        BindingKind::Sampler { .. } => return None,
    })
}

fn binding_role(access: Option<&AccessSet>, binding: &Binding) -> Option<ShaderBindingAccess> {
    let access = access?;
    let class = binding_class(binding.kind)?;
    access.access(class, binding.group, binding.binding)
}

fn binding_use(
    kind: BindingKind,
    mode: WriteMode,
    role: Option<ShaderBindingAccess>,
) -> Option<BindingUse> {
    let Some(role) = role else {
        return Some(BindingUse::of(kind, mode));
    };
    if matches!(kind, BindingKind::Sampler { .. }) {
        return Some(BindingUse::Sampler);
    }
    if !role.used() {
        return None;
    }
    if matches!(
        kind,
        BindingKind::StorageBuffer { .. }
            | BindingKind::StorageImage { .. }
            | BindingKind::Tensor { .. }
    ) {
        return Some(match (role.read, role.write) {
            (_, true) => match mode {
                WriteMode::AtomicCommutative => BindingUse::StorageAtomicWrite,
                WriteMode::General if role.read => BindingUse::StorageWrite,
                WriteMode::General => BindingUse::StorageWriteOnly,
            },
            (true, false) | (false, false) => BindingUse::StorageRead,
        });
    }
    Some(BindingUse::of(kind, mode))
}

fn binding_write_layers(access: Option<&AccessSet>, binding: &Binding) -> Option<Option<u64>> {
    let access = access?;
    let class = binding_class(binding.kind)?;
    access.write_layers(class, binding.group, binding.binding)
}

fn merge_write_layers(
    current: Option<Option<u64>>,
    incoming: Option<Option<u64>>,
) -> Option<Option<u64>> {
    match (current, incoming) {
        (None, value) | (value, None) => value,
        (Some(Some(left)), Some(Some(right))) => Some(Some(left | right)),
        _ => Some(None),
    }
}

fn element_role(
    access: Option<&AccessSet>,
    binding: &Binding,
    element: u32,
) -> Option<ShaderBindingAccess> {
    let access = access?;
    let class = binding_class(binding.kind)?;
    access.element_access(class, binding.group, binding.binding, element)
}

#[derive(Clone, Debug)]
struct ElementUse {
    kind: BindingKind,
    mode: WriteMode,
    elements: ElementAccess,
}

impl ElementUse {
    fn new(kind: BindingKind, mode: WriteMode, elements: ElementAccess) -> Self {
        Self {
            kind,
            mode,
            elements,
        }
    }

    fn merge(&mut self, other: &ElementUse) -> bool {
        if self.kind != other.kind || self.mode != other.mode {
            return false;
        }
        self.elements
            .reads
            .extend(other.elements.reads.iter().copied());
        self.elements
            .writes
            .extend(other.elements.writes.iter().copied());
        self.elements.reads_all |= other.elements.reads_all;
        self.elements.writes_all |= other.elements.writes_all;
        true
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ReflectedUse {
    pub(crate) usage: BindingUse,
    pub(crate) stages: u64,
    pub(crate) write_layers: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct ReflectedBinding {
    pub(crate) usage: BindingUse,
    pub(crate) stages: u64,
    elements: Option<ElementUse>,
    write_layers: Option<Option<u64>>,
}

impl ReflectedBinding {
    pub(crate) fn usage_for(&self, array_index: u32) -> Option<BindingUse> {
        let Some(elements) = &self.elements else {
            return Some(self.usage);
        };
        let role = elements.elements.access(array_index);
        if !role.used() {
            return None;
        }
        binding_use(elements.kind, elements.mode, Some(role))
    }

    pub(crate) fn resolved(&self, array_index: u32) -> Option<ReflectedUse> {
        Some(ReflectedUse {
            usage: self.usage_for(array_index)?,
            stages: self.stages,
            write_layers: self.write_layers.flatten(),
        })
    }
}

pub(crate) struct ReflectedBindings {
    pub(crate) complete: bool,
    pub(crate) bindings: BTreeMap<(u32, u32), ReflectedBinding>,
}

type BufferContentCache = BTreeMap<(u32, u64, ObjectId), Option<Rc<Vec<u8>>>>;

type AccessKey = (ObjectId, bool, Vec<(u32, u64)>, Vec<u8>);

pub struct HeapModel {
    host_records: Vec<HostDescriptorRecord>,
    host_cursor: std::cell::Cell<usize>,
    descriptors: RefCell<BTreeMap<(ObjectId, u64), DescriptorRecord>>,
    relocations: RefCell<BTreeMap<ObjectId, BTreeSet<u64>>>,
    reflections: RefCell<BTreeMap<ObjectId, Option<Rc<Reflection>>>>,
    accesses: RefCell<BTreeMap<AccessKey, Option<Rc<AccessSet>>>>,
    contents: RefCell<BufferContentCache>,
}

impl HeapModel {
    pub fn new(capture: &Capture) -> Self {
        let mut host_records = Vec::new();
        for write in &capture.host_descriptor_writes {
            for (resource, range) in write.resources.iter().zip(&write.ranges) {
                host_records.push(HostDescriptorRecord {
                    sequence: write.sequence,
                    memory: range.memory,
                    offset: range.offset,
                    record: DescriptorRecord {
                        range_size: range.size,
                        resource: resource.clone(),
                    },
                });
            }
        }
        host_records.sort_by_key(|record| record.sequence);
        Self {
            host_records,
            host_cursor: std::cell::Cell::new(0),
            descriptors: RefCell::new(BTreeMap::new()),
            relocations: RefCell::new(BTreeMap::new()),
            reflections: RefCell::new(BTreeMap::new()),
            accesses: RefCell::new(BTreeMap::new()),
            contents: RefCell::new(BTreeMap::new()),
        }
    }

    pub(crate) fn advance_to(&self, sequence: u64) {
        let mut cursor = self.host_cursor.get();
        let mut descriptors = self.descriptors.borrow_mut();
        while let Some(record) = self.host_records.get(cursor) {
            if record.sequence >= sequence {
                break;
            }
            let end = record
                .offset
                .saturating_add(record.record.range_size.max(1));
            invalidate_range(&mut descriptors, record.memory, record.offset, end);
            descriptors.insert((record.memory, record.offset), record.record.clone());
            cursor += 1;
        }
        self.host_cursor.set(cursor);
    }

    pub(crate) fn apply_event_writes(&self, capture: &Capture, edges: &[ResourceEdge]) {
        let mut descriptors = self.descriptors.borrow_mut();
        for edge in edges {
            if !edge.access.writes() {
                continue;
            }
            let Some((memory, bind, buffer_size)) = buffer_memory(capture, edge.resource) else {
                continue;
            };
            let (offset, size) = match edge.span {
                ResourceSpan::Whole => (0, buffer_size),
                ResourceSpan::Bytes { offset, size } => (offset, size),
                ResourceSpan::Subresource(_) | ResourceSpan::ImageRegion { .. } => continue,
            };
            let start = bind.saturating_add(offset);
            let end = start
                .saturating_add(size)
                .min(bind.saturating_add(buffer_size));
            invalidate_range(&mut descriptors, memory, start, end);
        }
    }

    pub(crate) fn copy_snapshot(
        &self,
        capture: &Capture,
        regions: &[(ObjectId, u64, ObjectId, u64, u64)],
    ) -> Vec<((ObjectId, u64), DescriptorRecord)> {
        let descriptors = self.descriptors.borrow();
        let mut copied = Vec::new();
        for &(source, source_offset, destination, destination_offset, size) in regions {
            let Some((source_memory, source_bind, _)) = buffer_memory(capture, source) else {
                continue;
            };
            let Some((destination_memory, destination_bind, _)) =
                buffer_memory(capture, destination)
            else {
                continue;
            };
            let start = source_bind.saturating_add(source_offset);
            let end = start.saturating_add(size);
            for (&(memory, offset), record) in
                descriptors.range((source_memory, 0)..(source_memory, end))
            {
                if memory != source_memory || offset < start {
                    continue;
                }
                let record_end = offset.saturating_add(record.range_size.max(1));
                if record_end > end {
                    continue;
                }
                let destination_offset = destination_bind
                    .saturating_add(destination_offset)
                    .saturating_add(offset - start);
                copied.push(((destination_memory, destination_offset), record.clone()));
            }
        }
        copied
    }

    pub(crate) fn apply_copied(&self, copied: Vec<((ObjectId, u64), DescriptorRecord)>) {
        let mut descriptors = self.descriptors.borrow_mut();
        for (key, record) in copied {
            let end = key.1.saturating_add(record.range_size.max(1));
            invalidate_range(&mut descriptors, key.0, key.1, end);
            descriptors.insert(key, record);
        }
    }

    pub(crate) fn address_patches(&self) -> Vec<AddressPatch> {
        let relocations = self.relocations.borrow();
        let mut patches = Vec::new();
        for (&buffer, offsets) in relocations.iter() {
            for &offset in offsets {
                patches.push(AddressPatch { buffer, offset });
            }
        }
        patches
    }

    fn record_address_patch(&self, buffer: ObjectId, offset: u64) {
        self.relocations
            .borrow_mut()
            .entry(buffer)
            .or_default()
            .insert(offset);
    }

    pub fn add_edges(
        &self,
        capture: &Capture,
        state: &DrawState,
        bind_point: u32,
        frame: u32,
        sequence: u64,
        sbt_regions: Option<&[SbtRegion]>,
        edges: &mut Vec<ResourceEdge>,
    ) -> Result<(), crate::frame::Error> {
        let stages = active_stages(capture, state, bind_point);
        for stage in stages {
            let stages_bits = access::shader_stage_bits(stage.stage_flags);
            let Some(reflection) = self.reflection(capture, stage.module, stage.object) else {
                if !stage.mappings.is_empty() {
                    self.fallback_mappings(capture, state, stage.mappings, stages_bits, edges)?;
                }
                continue;
            };
            if reflection.heap_complete {
                let heap_bindings = entry_heap_bindings(&reflection, stage.entry_point);
                if !heap_bindings.is_empty() {
                    self.add_heap_bindings(capture, state, &heap_bindings, stages_bits, edges)?;
                }
            } else {
                self.fallback_heaps(capture, state, stages_bits, edges)?;
            }
            let access = self.stage_access(capture, state, &stage);
            if stage.mappings.is_empty() {
                continue;
            }
            let bindings = entry_bindings(&reflection, stage.entry_point);
            let records = if stage.mappings.iter().any(|mapping| {
                matches!(
                    mapping.source,
                    MappingSource::ShaderRecordIndex { .. }
                        | MappingSource::ShaderRecordData { .. }
                        | MappingSource::ShaderRecordAddress { .. }
                )
            }) {
                sbt_records(capture, state, &stage, sbt_regions)
            } else {
                Vec::new()
            };
            for binding in bindings {
                let role = binding_role(access.as_deref(), &binding);
                if role.is_some_and(|role| !role.used()) {
                    continue;
                }
                let Some(mapping) = stage
                    .mappings
                    .iter()
                    .find(|mapping| mapping_covers(mapping, &binding))
                else {
                    continue;
                };
                let uses_record = matches!(
                    mapping.source,
                    MappingSource::ShaderRecordIndex { .. }
                        | MappingSource::ShaderRecordData { .. }
                        | MappingSource::ShaderRecordAddress { .. }
                );
                let indices = match binding.array {
                    ArrayShape::Scalar => Some(vec![0]),
                    ArrayShape::Fixed(length) if length <= ARRAY_ENUMERATION_LIMIT => {
                        Some((0..length).collect())
                    }
                    ArrayShape::Fixed(_) | ArrayShape::Runtime => None,
                };
                let Some(indices) = indices else {
                    self.fallback_binding(capture, state, &binding, role, stages_bits, edges)?;
                    continue;
                };
                if uses_record && records.is_empty() {
                    if matches!(mapping.source, MappingSource::ShaderRecordIndex { .. }) {
                        self.fallback_binding(capture, state, &binding, role, stages_bits, edges)?;
                    }
                    continue;
                }
                let sources = if uses_record {
                    records
                        .iter()
                        .map(Some)
                        .collect::<Vec<Option<&SbtRecord>>>()
                } else {
                    vec![None]
                };
                for record in sources {
                    for &array_index in &indices {
                        let element_role =
                            match element_role(access.as_deref(), &binding, array_index) {
                                Some(role) if !role.used() => continue,
                                role => role,
                            };
                        self.resolve_binding(
                            capture,
                            state,
                            &stage,
                            &binding,
                            element_role,
                            mapping,
                            array_index,
                            record,
                            frame,
                            sequence,
                            stages_bits,
                            edges,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    fn reflection(
        &self,
        capture: &Capture,
        module: ObjectId,
        object: bool,
    ) -> Option<Rc<Reflection>> {
        if let Some(cached) = self.reflections.borrow().get(&module) {
            return cached.clone();
        }
        let parsed = capture
            .objects
            .get(module)
            .and_then(|entry| match &entry.object {
                Object::Shader(shader) if !object => Reflection::parse(&shader.code).ok(),
                Object::ShaderObject(shader) if object && shader.code_type == SPIRV_CODE_TYPE => {
                    if !shader.code.len().is_multiple_of(4) || shader.code.is_empty() {
                        return None;
                    }
                    let words: Vec<u32> = shader
                        .code
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|chunk| u32::from_le_bytes(*chunk))
                        .collect();
                    Reflection::parse(&words).ok()
                }
                _ => None,
            })
            .map(Rc::new);
        self.reflections.borrow_mut().insert(module, parsed.clone());
        parsed
    }

    fn stage_access(
        &self,
        capture: &Capture,
        state: &DrawState,
        stage: &Stage<'_>,
    ) -> Option<Rc<AccessSet>> {
        let baseline = self.access(
            capture,
            stage.module,
            stage.object,
            stage.specialization,
            &[],
        );
        let access = baseline?;
        if !access.push_indexed {
            return Some(access);
        }
        let push = stage_push_constants(state, stage.stage_flags);
        if push.is_empty() {
            return Some(access);
        }
        self.access(
            capture,
            stage.module,
            stage.object,
            stage.specialization,
            &push,
        )
    }

    fn access(
        &self,
        capture: &Capture,
        module: ObjectId,
        object: bool,
        specialization: &Specialization,
        push: &[u8],
    ) -> Option<Rc<AccessSet>> {
        let key = (module, object, specialization.values(), push.to_vec());
        if let Some(cached) = self.accesses.borrow().get(&key) {
            return cached.clone();
        }
        let parsed = capture
            .objects
            .get(module)
            .and_then(|entry| match &entry.object {
                Object::Shader(shader) if !object => {
                    godray_shader::access::spirv_specialized_with_push(&shader.code, &key.2, push)
                }
                Object::ShaderObject(shader) if object && shader.code_type == SPIRV_CODE_TYPE => {
                    if !shader.code.len().is_multiple_of(4) || shader.code.is_empty() {
                        return None;
                    }
                    let words: Vec<u32> = shader
                        .code
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|chunk| u32::from_le_bytes(*chunk))
                        .collect();
                    godray_shader::access::spirv_specialized_with_push(&words, &key.2, push)
                }
                _ => None,
            })
            .map(Rc::new);
        self.accesses.borrow_mut().insert(key, parsed.clone());
        parsed
    }

    pub(crate) fn reflected_bindings(
        &self,
        capture: &Capture,
        state: &DrawState,
        bind_point: u32,
    ) -> ReflectedBindings {
        let stages = active_stages(capture, state, bind_point);
        if stages.is_empty() {
            return ReflectedBindings {
                complete: false,
                bindings: BTreeMap::new(),
            };
        }
        let mut complete = true;
        let mut bindings: BTreeMap<(u32, u32), ReflectedBinding> = BTreeMap::new();
        for stage in stages {
            let stage_bits = access::shader_stage_bits(stage.stage_flags);
            let Some(reflection) = self.reflection(capture, stage.module, stage.object) else {
                complete = false;
                continue;
            };
            let resolved = reflection
                .entry_points
                .iter()
                .position(|entry| entry.name == stage.entry_point)
                .or_else(|| (reflection.entry_points.len() == 1).then_some(0));
            if resolved.is_none() {
                complete = false;
                continue;
            }
            let access = self.stage_access(capture, state, &stage);
            let list = entry_bindings(&reflection, stage.entry_point);
            if list.is_empty() && !reflection.bindings.is_empty() {
                complete = false;
            }
            for binding in list {
                let role = binding_role(access.as_deref(), &binding);
                let Some(usage) = binding_use(binding.kind, binding.write_mode, role) else {
                    continue;
                };
                let elements = access.as_deref().and_then(|access| {
                    let class = binding_class(binding.kind)?;
                    let elements =
                        access.element_accesses(class, binding.group, binding.binding)?;
                    Some(ElementUse::new(binding.kind, binding.write_mode, elements))
                });
                let write_layers = if binding.array == ArrayShape::Scalar {
                    binding_write_layers(access.as_deref(), &binding)
                } else {
                    None
                };
                bindings
                    .entry((binding.group, binding.binding))
                    .and_modify(|existing| {
                        existing.usage = existing.usage.merge(usage);
                        existing.stages |= stage_bits;
                        existing.write_layers =
                            merge_write_layers(existing.write_layers, write_layers);
                        existing.elements = match (existing.elements.take(), &elements) {
                            (Some(mut current), Some(incoming)) => {
                                current.merge(incoming).then_some(current)
                            }
                            (Some(current), None) => Some(current),
                            (None, _) => None,
                        };
                    })
                    .or_insert(ReflectedBinding {
                        usage,
                        stages: stage_bits,
                        elements,
                        write_layers,
                    });
            }
        }
        ReflectedBindings { complete, bindings }
    }

    pub(crate) fn buffer_bytes(
        &self,
        capture: &Capture,
        frame: u32,
        sequence: u64,
        buffer: ObjectId,
    ) -> Option<Rc<Vec<u8>>> {
        self.buffer_content(capture, frame, sequence, buffer)
    }

    fn buffer_content(
        &self,
        capture: &Capture,
        frame: u32,
        sequence: u64,
        buffer: ObjectId,
    ) -> Option<Rc<Vec<u8>>> {
        let key = (frame, sequence, buffer);
        if let Some(cached) = self.contents.borrow().get(&key) {
            return cached.clone();
        }
        let content = capture
            .resource_content(frame, buffer)
            .and_then(|content| {
                content
                    .at(ContentStage::Start)
                    .or_else(|| content.at(ContentStage::End))
            })
            .filter(|snapshot| snapshot.is_complete())
            .and_then(|snapshot| match &snapshot.content {
                Content::Buffer { data, .. } => Some(data.clone()),
                _ => None,
            })
            .map(|mut data| {
                let binding = capture.objects.get(buffer).and_then(|entry| {
                    if let Object::Buffer(buffer) = &entry.object {
                        Some(buffer.memory)
                    } else {
                        None
                    }
                });
                for operation in capture.frame_ops_for(frame) {
                    let FrameOp::HostWrite(write) = operation else {
                        continue;
                    };
                    if write.sequence >= sequence {
                        continue;
                    }
                    let (start, source) = if write.resource == buffer {
                        (write.offset, 0u64)
                    } else {
                        let Some(binding) = binding else {
                            continue;
                        };
                        let Some(memory) = binding.memory else {
                            continue;
                        };
                        if memory != write.memory || binding.size == 0 {
                            continue;
                        }
                        let first = write.memory_offset.max(binding.offset);
                        let last = write
                            .memory_offset
                            .saturating_add(write.data.len() as u64)
                            .min(binding.offset.saturating_add(binding.size));
                        if last <= first {
                            continue;
                        }
                        (first - binding.offset, first - write.memory_offset)
                    };
                    let Ok(start) = usize::try_from(start) else {
                        continue;
                    };
                    let Ok(source) = usize::try_from(source) else {
                        continue;
                    };
                    let available = write.data.len().saturating_sub(source);
                    let end = start.saturating_add(available);
                    if end > data.len() {
                        continue;
                    }
                    data[start..end].copy_from_slice(&write.data[source..source + end - start]);
                }
                Rc::new(data)
            });
        self.contents.borrow_mut().insert(key, content.clone());
        content
    }

    fn read_buffer_u32(
        &self,
        capture: &Capture,
        frame: u32,
        sequence: u64,
        buffer: ObjectId,
        offset: u64,
    ) -> Option<u32> {
        let content = self.buffer_content(capture, frame, sequence, buffer)?;
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(4)?;
        let bytes = content.get(start..end)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    }

    fn read_buffer_u64(
        &self,
        capture: &Capture,
        frame: u32,
        sequence: u64,
        buffer: ObjectId,
        offset: u64,
    ) -> Option<u64> {
        let content = self.buffer_content(capture, frame, sequence, buffer)?;
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(8)?;
        let bytes = content.get(start..end)?;
        Some(u64::from_le_bytes(bytes.try_into().ok()?))
    }

    fn current(&self, memory: ObjectId, offset: u64) -> Option<DescriptorRecord> {
        self.descriptors.borrow().get(&(memory, offset)).cloned()
    }

    fn resolve_binding(
        &self,
        capture: &Capture,
        state: &DrawState,
        stage: &Stage<'_>,
        binding: &Binding,
        role: Option<ShaderBindingAccess>,
        mapping: &ShaderMapping,
        array_index: u32,
        record: Option<&SbtRecord>,
        frame: u32,
        sequence: u64,
        stages: u64,
        edges: &mut Vec<ResourceEdge>,
    ) -> Result<(), crate::frame::Error> {
        let shader_index =
            u64::from(binding.binding - mapping.first_binding) + u64::from(array_index);
        let embedded_sampler = mapping_embedded_sampler(&mapping.source);
        let sampler_mapping = matches!(binding.kind, BindingKind::Sampler { .. })
            || matches!(
                binding.kind,
                BindingKind::SampledImage { combined: true, .. }
            );
        if sampler_mapping
            && !embedded_sampler
            && let Some(heap) = state.heap.sampler_heap
        {
            push_whole_heap_read(capture, heap, stages, edges, false)?;
        }
        match &mapping.source {
            MappingSource::ConstantOffset {
                heap_offset,
                heap_array_stride,
                ..
            } => {
                if matches!(binding.kind, BindingKind::Sampler { .. }) {
                    return Ok(());
                }
                let offset = u64::from(*heap_offset)
                    .saturating_add(shader_index.saturating_mul(u64::from(*heap_array_stride)));
                self.push_descriptor_at(
                    capture,
                    state,
                    binding.kind,
                    binding.write_mode,
                    role,
                    offset,
                    stages,
                    edges,
                )
            }
            MappingSource::PushIndex {
                heap_offset,
                push_offset,
                heap_index_stride,
                heap_array_stride,
                use_combined_image_sampler_index,
                ..
            } => {
                let Some(raw) = state.heap.read_u32(mapping.push_bank, *push_offset) else {
                    return self.fallback_binding(capture, state, binding, role, stages, edges);
                };
                let index = decode_index(raw, *use_combined_image_sampler_index, binding.kind);
                let offset = u64::from(*heap_offset)
                    .saturating_add(u64::from(index).saturating_mul(u64::from(*heap_index_stride)))
                    .saturating_add(shader_index.saturating_mul(u64::from(*heap_array_stride)));
                if matches!(binding.kind, BindingKind::Sampler { .. }) {
                    return Ok(());
                }
                self.push_descriptor_at(
                    capture,
                    state,
                    binding.kind,
                    binding.write_mode,
                    role,
                    offset,
                    stages,
                    edges,
                )
            }
            MappingSource::IndirectIndex {
                heap_offset,
                push_offset,
                address_offset,
                heap_index_stride,
                heap_array_stride,
                use_combined_image_sampler_index,
                ..
            } => {
                let Some(address) = state.heap.read_u64(mapping.push_bank, *push_offset) else {
                    return Ok(());
                };
                let Some((buffer, buffer_offset)) =
                    buffer_at_address(capture, address, stage.device)
                else {
                    return Ok(());
                };
                let index_offset = buffer_offset.saturating_add(u64::from(*address_offset));
                push_buffer_read(
                    capture,
                    buffer,
                    index_offset,
                    4,
                    AccessDetail::of(
                        stages,
                        access::bits::SHADER_STORAGE_READ,
                        access::bits::NONE,
                    ),
                    edges,
                )?;
                let Some(raw) =
                    self.read_buffer_u32(capture, frame, sequence, buffer, index_offset)
                else {
                    return self.fallback_binding(capture, state, binding, role, stages, edges);
                };
                let index = decode_index(raw, *use_combined_image_sampler_index, binding.kind);
                let offset = u64::from(*heap_offset)
                    .saturating_add(u64::from(index).saturating_mul(u64::from(*heap_index_stride)))
                    .saturating_add(shader_index.saturating_mul(u64::from(*heap_array_stride)));
                if matches!(binding.kind, BindingKind::Sampler { .. }) {
                    return Ok(());
                }
                self.push_descriptor_at(
                    capture,
                    state,
                    binding.kind,
                    binding.write_mode,
                    role,
                    offset,
                    stages,
                    edges,
                )
            }
            MappingSource::IndirectIndexArray {
                heap_offset,
                push_offset,
                address_offset,
                heap_index_stride,
                use_combined_image_sampler_index,
                ..
            } => {
                let Some(address) = state.heap.read_u64(mapping.push_bank, *push_offset) else {
                    return Ok(());
                };
                let Some((buffer, buffer_offset)) =
                    buffer_at_address(capture, address, stage.device)
                else {
                    return Ok(());
                };
                let index_offset = buffer_offset
                    .saturating_add(u64::from(*address_offset))
                    .saturating_add(shader_index.saturating_mul(4));
                push_buffer_read(
                    capture,
                    buffer,
                    index_offset,
                    4,
                    AccessDetail::of(
                        stages,
                        access::bits::SHADER_STORAGE_READ,
                        access::bits::NONE,
                    ),
                    edges,
                )?;
                let Some(raw) =
                    self.read_buffer_u32(capture, frame, sequence, buffer, index_offset)
                else {
                    return self.fallback_binding(capture, state, binding, role, stages, edges);
                };
                let index = decode_index(raw, *use_combined_image_sampler_index, binding.kind);
                let offset = u64::from(*heap_offset)
                    .saturating_add(u64::from(index).saturating_mul(u64::from(*heap_index_stride)));
                if matches!(binding.kind, BindingKind::Sampler { .. }) {
                    return Ok(());
                }
                self.push_descriptor_at(
                    capture,
                    state,
                    binding.kind,
                    binding.write_mode,
                    role,
                    offset,
                    stages,
                    edges,
                )
            }
            MappingSource::ResourceHeapData {
                heap_offset,
                push_offset,
            } => {
                let Some(heap) = state.heap.resource_heap else {
                    return Ok(());
                };
                let Some(extra) = state.heap.read_u32(mapping.push_bank, *push_offset) else {
                    return push_whole_heap_read(capture, heap, stages, edges, true);
                };
                let start = u64::from(*heap_offset).saturating_add(u64::from(extra));
                let available = heap.size.saturating_sub(start);
                let length = binding
                    .buffer_size
                    .map(u64::from)
                    .unwrap_or(available)
                    .min(available);
                push_heap_range(capture, heap, start, length, stages, true, edges)
            }
            MappingSource::PushData { .. } => Ok(()),
            MappingSource::PushAddress { offset } => {
                let Some(address) = state.heap.read_u64(mapping.push_bank, *offset) else {
                    return Ok(());
                };
                push_resolved_address(
                    capture,
                    address,
                    stage.device,
                    binding.kind,
                    binding.write_mode,
                    role,
                    stages,
                    edges,
                )
            }
            MappingSource::IndirectAddress {
                push_offset,
                address_offset,
            } => {
                let Some(address) = state.heap.read_u64(mapping.push_bank, *push_offset) else {
                    return Ok(());
                };
                let Some((buffer, buffer_offset)) =
                    buffer_at_address(capture, address, stage.device)
                else {
                    return Ok(());
                };
                let target_offset = buffer_offset.saturating_add(u64::from(*address_offset));
                push_buffer_read(
                    capture,
                    buffer,
                    target_offset,
                    8,
                    AccessDetail::of(
                        stages,
                        access::bits::SHADER_STORAGE_READ,
                        access::bits::NONE,
                    ),
                    edges,
                )?;
                let Some(target) =
                    self.read_buffer_u64(capture, frame, sequence, buffer, target_offset)
                else {
                    return Ok(());
                };
                if target != 0 {
                    self.record_address_patch(buffer, target_offset);
                }
                push_resolved_address(
                    capture,
                    target,
                    stage.device,
                    binding.kind,
                    binding.write_mode,
                    role,
                    stages,
                    edges,
                )
            }
            MappingSource::ShaderRecordIndex {
                heap_offset,
                shader_record_offset,
                heap_index_stride,
                heap_array_stride,
                use_combined_image_sampler_index,
                ..
            } => {
                let Some(record) = record else {
                    return Ok(());
                };
                let field_offset = record
                    .data_offset
                    .checked_add(u64::from(*shader_record_offset))
                    .filter(|offset| {
                        offset.saturating_add(4).saturating_sub(record.data_offset)
                            <= record.data_length
                    });
                let Some(field_offset) = field_offset else {
                    return Ok(());
                };
                push_buffer_read(
                    capture,
                    record.buffer,
                    field_offset,
                    4,
                    AccessDetail::of(
                        stages,
                        access::bits::SHADER_STORAGE_READ,
                        access::bits::NONE,
                    ),
                    edges,
                )?;
                let Some(raw) =
                    self.read_buffer_u32(capture, frame, sequence, record.buffer, field_offset)
                else {
                    return self.fallback_binding(capture, state, binding, role, stages, edges);
                };
                let index = decode_index(raw, *use_combined_image_sampler_index, binding.kind);
                let offset = u64::from(*heap_offset)
                    .saturating_add(u64::from(index).saturating_mul(u64::from(*heap_index_stride)))
                    .saturating_add(shader_index.saturating_mul(u64::from(*heap_array_stride)));
                if matches!(binding.kind, BindingKind::Sampler { .. }) {
                    return Ok(());
                }
                self.push_descriptor_at(
                    capture,
                    state,
                    binding.kind,
                    binding.write_mode,
                    role,
                    offset,
                    stages,
                    edges,
                )
            }
            MappingSource::ShaderRecordData { offset } => {
                let Some(record) = record else {
                    return Ok(());
                };
                let start = u64::from(*offset);
                let Some(remaining) = record.data_length.checked_sub(start) else {
                    return Ok(());
                };
                let length = binding
                    .buffer_size
                    .map(u64::from)
                    .unwrap_or(remaining)
                    .min(remaining);
                let Some(absolute) = record.data_offset.checked_add(start) else {
                    return Ok(());
                };
                push_buffer_read(
                    capture,
                    record.buffer,
                    absolute,
                    length,
                    access::uniform_read_detail(stages),
                    edges,
                )
            }
            MappingSource::ShaderRecordAddress { offset } => {
                let Some(record) = record else {
                    return Ok(());
                };
                let field_offset =
                    record
                        .data_offset
                        .checked_add(u64::from(*offset))
                        .filter(|offset| {
                            offset.saturating_add(8).saturating_sub(record.data_offset)
                                <= record.data_length
                        });
                let Some(field_offset) = field_offset else {
                    return Ok(());
                };
                push_buffer_read(
                    capture,
                    record.buffer,
                    field_offset,
                    8,
                    AccessDetail::of(
                        stages,
                        access::bits::SHADER_STORAGE_READ,
                        access::bits::NONE,
                    ),
                    edges,
                )?;
                let Some(address) =
                    self.read_buffer_u64(capture, frame, sequence, record.buffer, field_offset)
                else {
                    return Ok(());
                };
                push_resolved_address(
                    capture,
                    address,
                    stage.device,
                    binding.kind,
                    binding.write_mode,
                    role,
                    stages,
                    edges,
                )
            }
        }
    }

    fn push_descriptor_at(
        &self,
        capture: &Capture,
        state: &DrawState,
        kind: BindingKind,
        write_mode: WriteMode,
        role: Option<ShaderBindingAccess>,
        descriptor_offset: u64,
        stages: u64,
        edges: &mut Vec<ResourceEdge>,
    ) -> Result<(), crate::frame::Error> {
        let Some(heap) = state.heap.resource_heap else {
            return Ok(());
        };
        if matches!(kind, BindingKind::Sampler { .. }) {
            return Ok(());
        }
        let Some((memory, memory_offset)) = heap_memory_offset(capture, heap, descriptor_offset)
        else {
            return self.fallback_kind(capture, state, kind, write_mode, role, stages, edges);
        };
        let Some(record) = self.current(memory, memory_offset) else {
            return self.fallback_kind(capture, state, kind, write_mode, role, stages, edges);
        };
        if !descriptor_matches(kind, &record.resource) {
            return self.fallback_kind(capture, state, kind, write_mode, role, stages, edges);
        }
        push_heap_range(
            capture,
            heap,
            descriptor_offset,
            record.range_size,
            stages,
            true,
            edges,
        )?;
        let (access, detail) = kind_detail_role(kind, write_mode, role, stages);
        push_resource_descriptor(capture, &record.resource, access, detail, edges)
    }

    fn fallback_binding(
        &self,
        capture: &Capture,
        state: &DrawState,
        binding: &Binding,
        role: Option<ShaderBindingAccess>,
        stages: u64,
        edges: &mut Vec<ResourceEdge>,
    ) -> Result<(), crate::frame::Error> {
        self.fallback_kind(
            capture,
            state,
            binding.kind,
            binding.write_mode,
            role,
            stages,
            edges,
        )
    }

    fn fallback_kind(
        &self,
        capture: &Capture,
        state: &DrawState,
        kind: BindingKind,
        write_mode: WriteMode,
        role: Option<ShaderBindingAccess>,
        stages: u64,
        edges: &mut Vec<ResourceEdge>,
    ) -> Result<(), crate::frame::Error> {
        let Some(heap) = state.heap.resource_heap else {
            return Ok(());
        };
        if matches!(kind, BindingKind::Sampler { .. }) {
            return Ok(());
        }
        let Some((memory, start, end)) = heap_memory_range(capture, heap) else {
            return Ok(());
        };
        push_whole_heap_read(capture, heap, stages, edges, true)?;
        let (access, detail) = kind_detail_role(kind, write_mode, role, stages);
        let descriptors = self.descriptors.borrow();
        for (&(candidate, _), record) in descriptors.range((memory, start)..(memory, end)) {
            if candidate != memory {
                continue;
            }
            if !descriptor_matches(kind, &record.resource) {
                continue;
            }
            push_resource_descriptor(capture, &record.resource, access, detail, edges)?;
        }
        Ok(())
    }

    fn add_heap_bindings(
        &self,
        capture: &Capture,
        state: &DrawState,
        bindings: &[ReflectedHeapBinding],
        stages: u64,
        edges: &mut Vec<ResourceEdge>,
    ) -> Result<(), crate::frame::Error> {
        let mut resource_uses: Vec<(BindingKind, WriteMode)> = Vec::new();
        let mut sampler_used = false;
        for binding in bindings {
            match binding.heap {
                HeapKind::Sampler => sampler_used = true,
                HeapKind::Resource => {
                    merge_heap_use(&mut resource_uses, binding.kind, binding.write_mode);
                }
            }
        }
        if sampler_used && let Some(heap) = state.heap.sampler_heap {
            push_whole_heap_read(capture, heap, stages, edges, false)?;
        }
        if resource_uses.is_empty() {
            return Ok(());
        }
        let Some(heap) = state.heap.resource_heap else {
            return Ok(());
        };
        push_whole_heap_read(capture, heap, stages, edges, true)?;
        let Some((memory, start, end)) = heap_memory_range(capture, heap) else {
            return Ok(());
        };
        let descriptors = self.descriptors.borrow();
        for (&(candidate, _), record) in descriptors.range((memory, start)..(memory, end)) {
            if candidate != memory {
                continue;
            }
            let mut access: Option<ResourceAccess> = None;
            let mut detail = AccessDetail::UNKNOWN;
            for &(kind, write_mode) in &resource_uses {
                if !descriptor_matches(kind, &record.resource) {
                    continue;
                }
                let (candidate_access, candidate_detail) = kind_detail(kind, write_mode, stages);
                access = Some(match access {
                    Some(existing) => merge_resource_access(existing, candidate_access),
                    None => candidate_access,
                });
                detail = detail.combine(candidate_detail);
            }
            if let Some(access) = access {
                push_resource_descriptor(capture, &record.resource, access, detail, edges)?;
            }
        }
        Ok(())
    }

    fn fallback_heaps(
        &self,
        capture: &Capture,
        state: &DrawState,
        stages: u64,
        edges: &mut Vec<ResourceEdge>,
    ) -> Result<(), crate::frame::Error> {
        if let Some(heap) = state.heap.resource_heap {
            push_whole_heap_read(capture, heap, stages, edges, true)?;
            if let Some((memory, start, end)) = heap_memory_range(capture, heap) {
                let descriptors = self.descriptors.borrow();
                for (&(candidate, _), record) in descriptors.range((memory, start)..(memory, end)) {
                    if candidate != memory {
                        continue;
                    }
                    let (access, detail) = descriptor_detail(&record.resource, stages);
                    push_resource_descriptor(capture, &record.resource, access, detail, edges)?;
                }
            }
        }
        if let Some(heap) = state.heap.sampler_heap {
            push_whole_heap_read(capture, heap, stages, edges, false)?;
        }
        Ok(())
    }

    fn fallback_mappings(
        &self,
        capture: &Capture,
        state: &DrawState,
        mappings: &[ShaderMapping],
        stages: u64,
        edges: &mut Vec<ResourceEdge>,
    ) -> Result<(), crate::frame::Error> {
        let heap_used = mappings.iter().any(|mapping| {
            matches!(
                mapping.source,
                MappingSource::ConstantOffset { .. }
                    | MappingSource::PushIndex { .. }
                    | MappingSource::IndirectIndex { .. }
                    | MappingSource::IndirectIndexArray { .. }
                    | MappingSource::ShaderRecordIndex { .. }
                    | MappingSource::ResourceHeapData { .. }
            )
        });
        if !heap_used {
            return Ok(());
        }
        let Some(heap) = state.heap.resource_heap else {
            return Ok(());
        };
        let Some((memory, start, end)) = heap_memory_range(capture, heap) else {
            return Ok(());
        };
        push_whole_heap_read(capture, heap, stages, edges, true)?;
        if let Some(sampler_heap) = state.heap.sampler_heap {
            push_whole_heap_read(capture, sampler_heap, stages, edges, false)?;
        }
        let descriptors = self.descriptors.borrow();
        for (&(candidate, _), record) in descriptors.range((memory, start)..(memory, end)) {
            if candidate != memory {
                continue;
            }
            let (access, detail) = descriptor_detail(&record.resource, stages);
            push_resource_descriptor(capture, &record.resource, access, detail, edges)?;
        }
        Ok(())
    }
}

fn invalidate_range(
    descriptors: &mut BTreeMap<(ObjectId, u64), DescriptorRecord>,
    memory: ObjectId,
    start: u64,
    end: u64,
) {
    if end <= start {
        return;
    }
    let stale: Vec<(ObjectId, u64)> = descriptors
        .range((memory, 0)..(memory, end))
        .filter(|((candidate, offset), record)| {
            *candidate == memory
                && *offset < end
                && offset.saturating_add(record.range_size.max(1)) > start
        })
        .map(|(key, _)| *key)
        .collect();
    for key in stale {
        descriptors.remove(&key);
    }
}

fn buffer_memory(capture: &Capture, buffer: ObjectId) -> Option<(ObjectId, u64, u64)> {
    let entry = capture.objects.get(buffer)?;
    let Object::Buffer(record) = &entry.object else {
        return None;
    };
    let memory = record.memory.memory?;
    Some((memory, record.memory.offset, record.size))
}

fn stage_push_constants(state: &DrawState, stages: u32) -> Vec<u8> {
    let mut end = 0usize;
    for range in &state.push_constants {
        if range.bank == 0 && range.stages & stages != 0 {
            end = end.max(range.offset as usize + range.data.len());
        }
    }
    if end == 0 {
        return Vec::new();
    }
    let mut bytes = vec![0u8; end];
    let mut covered = vec![false; end];
    for range in state.push_constants.iter().rev() {
        if range.bank != 0 || range.stages & stages == 0 {
            continue;
        }
        let start = range.offset as usize;
        for (index, byte) in range.data.iter().enumerate() {
            let slot = start + index;
            if !covered[slot] {
                bytes[slot] = *byte;
                covered[slot] = true;
            }
        }
    }
    bytes
}

fn active_stages<'a>(
    capture: &'a Capture,
    state: &'a DrawState,
    bind_point: u32,
) -> Vec<Stage<'a>> {
    let mut stages = Vec::new();
    match bind_point {
        GRAPHICS_BIND_POINT => {
            if let Some(pipeline) = state.pipeline
                && let Some(entry) = capture.objects.get(pipeline)
                && let Object::GraphicsPipeline(record) = &entry.object
            {
                let mut visiting = BTreeSet::new();
                collect_graphics_stages(capture, record, entry.device, &mut stages, &mut visiting);
                if let Some(group) = state.shader_groups.get(&GRAPHICS_BIND_POINT)
                    && let Some(group) = record.shader_groups.get(*group as usize)
                {
                    for stage in &group.stages {
                        stages.push(Stage {
                            stage_flags: stage.stage,
                            entry_point: &stage.entry_point,
                            module: stage.module,
                            object: false,
                            mappings: &stage.mappings,
                            specialization: &stage.specialization,
                            device: entry.device,
                        });
                    }
                }
            }
        }
        COMPUTE_BIND_POINT => {
            if let Some(pipeline) = state.compute_pipeline
                && let Some(entry) = capture.objects.get(pipeline)
                && let Object::ComputePipeline(record) = &entry.object
            {
                stages.push(Stage {
                    stage_flags: record.stage.stage,
                    entry_point: &record.stage.entry_point,
                    module: record.stage.module,
                    object: false,
                    mappings: &record.stage.mappings,
                    specialization: &record.stage.specialization,
                    device: entry.device,
                });
            }
        }
        RAY_TRACING_BIND_POINT => {
            if let Some(pipeline) = state.ray_tracing_pipeline
                && let Some(entry) = capture.objects.get(pipeline)
                && let Object::RayTracingPipeline(record) = &entry.object
            {
                let mut visiting = BTreeSet::new();
                collect_ray_stages(capture, record, entry.device, &mut stages, &mut visiting);
            }
        }
        SUBPASS_SHADING_BIND_POINT => {
            if let Some(pipeline) = state.subpass_pipeline
                && let Some(entry) = capture.objects.get(pipeline)
                && let Object::ComputePipeline(record) = &entry.object
            {
                stages.push(Stage {
                    stage_flags: record.stage.stage,
                    entry_point: &record.stage.entry_point,
                    module: record.stage.module,
                    object: false,
                    mappings: &record.stage.mappings,
                    specialization: &record.stage.specialization,
                    device: entry.device,
                });
            }
        }
        _ => {}
    }
    for (stage_flags, id) in &state.shader_objects {
        if let Some(entry) = capture.objects.get(*id)
            && let Object::ShaderObject(object) = &entry.object
        {
            stages.push(Stage {
                stage_flags: *stage_flags,
                entry_point: &object.entry_point,
                module: *id,
                object: true,
                mappings: &object.mappings,
                specialization: &object.specialization,
                device: entry.device,
            });
        }
    }
    stages
}

fn collect_graphics_stages<'a>(
    capture: &'a Capture,
    pipeline: &'a godray_model::vulkan::GraphicsPipeline,
    device: Option<u32>,
    stages: &mut Vec<Stage<'a>>,
    visiting: &mut BTreeSet<ObjectId>,
) {
    for stage in &pipeline.stages {
        stages.push(Stage {
            stage_flags: stage.stage,
            entry_point: &stage.entry_point,
            module: stage.module,
            object: false,
            mappings: &stage.mappings,
            specialization: &stage.specialization,
            device,
        });
    }
    for library in &pipeline.libraries {
        if !visiting.insert(*library) {
            continue;
        }
        if let Some(entry) = capture.objects.get(*library)
            && let Object::GraphicsPipeline(library_pipeline) = &entry.object
        {
            collect_graphics_stages(capture, library_pipeline, entry.device, stages, visiting);
        }
    }
}

fn collect_ray_stages<'a>(
    capture: &'a Capture,
    pipeline: &'a godray_model::vulkan::RayTracingPipeline,
    device: Option<u32>,
    stages: &mut Vec<Stage<'a>>,
    visiting: &mut BTreeSet<ObjectId>,
) {
    for stage in &pipeline.stages {
        stages.push(Stage {
            stage_flags: stage.stage,
            entry_point: &stage.entry_point,
            module: stage.module,
            object: false,
            mappings: &stage.mappings,
            specialization: &stage.specialization,
            device,
        });
    }
    for library in &pipeline.libraries {
        if !visiting.insert(*library) {
            continue;
        }
        if let Some(entry) = capture.objects.get(*library)
            && let Object::RayTracingPipeline(library_pipeline) = &entry.object
        {
            collect_ray_stages(capture, library_pipeline, entry.device, stages, visiting);
        }
    }
}

fn entry_bindings(reflection: &Reflection, entry_point: &str) -> Vec<Binding> {
    let index = reflection
        .entry_points
        .iter()
        .position(|entry| entry.name == entry_point)
        .or_else(|| (reflection.entry_points.len() == 1).then_some(0));
    let bindings = index
        .and_then(|index| reflection.bindings_of(index))
        .map(|bindings| bindings.into_iter().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    if bindings.is_empty() && !reflection.bindings.is_empty() {
        return reflection.bindings.clone();
    }
    bindings
}

fn entry_heap_bindings(reflection: &Reflection, entry_point: &str) -> Vec<ReflectedHeapBinding> {
    let index = reflection
        .entry_points
        .iter()
        .position(|entry| entry.name == entry_point)
        .or_else(|| (reflection.entry_points.len() == 1).then_some(0));
    let bindings = index
        .and_then(|index| reflection.heap_bindings_of(index))
        .map(|bindings| bindings.into_iter().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    if bindings.is_empty() && !reflection.heap_bindings.is_empty() {
        return reflection.heap_bindings.clone();
    }
    bindings
}

fn mapping_covers(mapping: &ShaderMapping, binding: &Binding) -> bool {
    mapping.descriptor_set == binding.group
        && binding.binding >= mapping.first_binding
        && binding.binding < mapping.first_binding.saturating_add(mapping.binding_count)
        && mask_matches(mapping.resource_mask, binding.kind)
}

fn mask_matches(mask: u32, kind: BindingKind) -> bool {
    let bit = match kind {
        BindingKind::Sampler { .. } => RESOURCE_TYPE_SAMPLER,
        BindingKind::SampledImage { combined: true, .. } => RESOURCE_TYPE_COMBINED_SAMPLED_IMAGE,
        BindingKind::SampledImage {
            combined: false, ..
        } => RESOURCE_TYPE_SAMPLED_IMAGE,
        BindingKind::InputAttachment => RESOURCE_TYPE_SAMPLED_IMAGE,
        BindingKind::StorageImage { read_only: true } => RESOURCE_TYPE_READ_ONLY_IMAGE,
        BindingKind::StorageImage { read_only: false } => RESOURCE_TYPE_READ_WRITE_IMAGE,
        BindingKind::UniformBuffer => RESOURCE_TYPE_UNIFORM_BUFFER,
        BindingKind::StorageBuffer { read_only: true } => RESOURCE_TYPE_READ_ONLY_STORAGE_BUFFER,
        BindingKind::StorageBuffer { read_only: false } => RESOURCE_TYPE_READ_WRITE_STORAGE_BUFFER,
        BindingKind::AccelerationStructure => RESOURCE_TYPE_ACCELERATION_STRUCTURE,
        BindingKind::Tensor { read_only: true } => RESOURCE_TYPE_READ_ONLY_STORAGE_BUFFER,
        BindingKind::Tensor { read_only: false } => RESOURCE_TYPE_READ_WRITE_STORAGE_BUFFER,
    };
    mask & bit != 0
}

fn mapping_embedded_sampler(source: &MappingSource) -> bool {
    match source {
        MappingSource::ConstantOffset { sampler, .. }
        | MappingSource::PushIndex { sampler, .. }
        | MappingSource::IndirectIndex { sampler, .. }
        | MappingSource::IndirectIndexArray { sampler, .. }
        | MappingSource::ShaderRecordIndex { sampler, .. } => sampler.is_some(),
        _ => false,
    }
}

fn decode_index(raw: u32, combined: bool, kind: BindingKind) -> u32 {
    if combined && matches!(kind, BindingKind::SampledImage { combined: true, .. }) {
        raw & 0x000F_FFFF
    } else {
        raw
    }
}

fn kind_detail_role(
    kind: BindingKind,
    write_mode: WriteMode,
    role: Option<ShaderBindingAccess>,
    stages: u64,
) -> (ResourceAccess, AccessDetail) {
    if let Some(role) = role
        && matches!(
            kind,
            BindingKind::StorageBuffer { .. }
                | BindingKind::StorageImage { .. }
                | BindingKind::Tensor { .. }
        )
    {
        return match (role.read, role.write) {
            (_, true) if write_mode == WriteMode::AtomicCommutative => (
                ResourceAccess::Write,
                access::storage_atomic_write_detail(stages),
            ),
            (true, true) => (
                ResourceAccess::ReadWrite,
                access::storage_readwrite_detail(stages),
            ),
            (true, false) => (ResourceAccess::Read, access::storage_read_detail(stages)),
            (false, true) => (ResourceAccess::Write, access::storage_write_detail(stages)),
            (false, false) => (ResourceAccess::Read, access::storage_read_detail(stages)),
        };
    }
    kind_detail(kind, write_mode, stages)
}

fn kind_detail(
    kind: BindingKind,
    write_mode: WriteMode,
    stages: u64,
) -> (ResourceAccess, AccessDetail) {
    match kind {
        BindingKind::UniformBuffer => (ResourceAccess::Read, access::uniform_read_detail(stages)),
        BindingKind::InputAttachment => {
            (ResourceAccess::Read, access::INPUT_ATTACHMENT_READ_DETAIL)
        }
        BindingKind::StorageBuffer { read_only: true } => {
            (ResourceAccess::Read, access::storage_read_detail(stages))
        }
        BindingKind::StorageBuffer { read_only: false } => match write_mode {
            WriteMode::General => (
                ResourceAccess::ReadWrite,
                access::storage_readwrite_detail(stages),
            ),
            WriteMode::AtomicCommutative => (
                ResourceAccess::Write,
                access::storage_atomic_write_detail(stages),
            ),
        },
        BindingKind::SampledImage { .. } | BindingKind::Sampler { .. } => {
            (ResourceAccess::Read, access::sampled_read_detail(stages))
        }
        BindingKind::StorageImage { read_only: true } => {
            (ResourceAccess::Read, access::storage_read_detail(stages))
        }
        BindingKind::StorageImage { read_only: false } => (
            ResourceAccess::ReadWrite,
            access::storage_readwrite_detail(stages),
        ),
        BindingKind::AccelerationStructure => (
            ResourceAccess::Read,
            AccessDetail::of(
                stages,
                access::bits::ACCELERATION_STRUCTURE_READ,
                access::bits::NONE,
            ),
        ),
        BindingKind::Tensor { read_only: true } => {
            (ResourceAccess::Read, access::storage_read_detail(stages))
        }
        BindingKind::Tensor { read_only: false } => (
            ResourceAccess::ReadWrite,
            access::storage_readwrite_detail(stages),
        ),
    }
}

fn merge_heap_use(uses: &mut Vec<(BindingKind, WriteMode)>, kind: BindingKind, mode: WriteMode) {
    if let Some((existing_kind, existing_mode)) = uses
        .iter_mut()
        .find(|(candidate, _)| same_heap_kind(*candidate, kind))
    {
        *existing_kind = merge_heap_kind(*existing_kind, kind);
        if mode == WriteMode::General {
            *existing_mode = WriteMode::General;
        }
        return;
    }
    uses.push((kind, mode));
}

fn same_heap_kind(left: BindingKind, right: BindingKind) -> bool {
    matches!(
        (left, right),
        (BindingKind::UniformBuffer, BindingKind::UniformBuffer)
            | (
                BindingKind::StorageBuffer { .. },
                BindingKind::StorageBuffer { .. }
            )
            | (
                BindingKind::StorageImage { .. },
                BindingKind::StorageImage { .. }
            )
            | (BindingKind::InputAttachment, BindingKind::InputAttachment)
            | (BindingKind::Sampler { .. }, BindingKind::Sampler { .. })
            | (
                BindingKind::SampledImage { .. },
                BindingKind::SampledImage { .. }
            )
            | (
                BindingKind::AccelerationStructure,
                BindingKind::AccelerationStructure
            )
            | (BindingKind::Tensor { .. }, BindingKind::Tensor { .. })
    )
}

fn merge_heap_kind(left: BindingKind, right: BindingKind) -> BindingKind {
    match (left, right) {
        (
            BindingKind::StorageBuffer { read_only: a },
            BindingKind::StorageBuffer { read_only: b },
        ) => BindingKind::StorageBuffer { read_only: a && b },
        (
            BindingKind::StorageImage { read_only: a },
            BindingKind::StorageImage { read_only: b },
        ) => BindingKind::StorageImage { read_only: a && b },
        (BindingKind::Tensor { read_only: a }, BindingKind::Tensor { read_only: b }) => {
            BindingKind::Tensor { read_only: a && b }
        }
        (BindingKind::Sampler { comparison: a }, BindingKind::Sampler { comparison: b }) => {
            BindingKind::Sampler { comparison: a || b }
        }
        (BindingKind::SampledImage { .. }, BindingKind::SampledImage { .. }) => left,
        _ => left,
    }
}

fn merge_resource_access(left: ResourceAccess, right: ResourceAccess) -> ResourceAccess {
    match (left, right) {
        (ResourceAccess::ReadWrite, _) | (_, ResourceAccess::ReadWrite) => {
            ResourceAccess::ReadWrite
        }
        (ResourceAccess::Write, _) | (_, ResourceAccess::Write) => ResourceAccess::Write,
        (ResourceAccess::Read, ResourceAccess::Read) => ResourceAccess::Read,
    }
}

fn descriptor_detail(resource: &ResourceDescriptor, stages: u64) -> (ResourceAccess, AccessDetail) {
    let descriptor_type = match resource {
        ResourceDescriptor::Buffer {
            descriptor_type, ..
        }
        | ResourceDescriptor::Image {
            descriptor_type, ..
        }
        | ResourceDescriptor::AccelerationStructure {
            descriptor_type, ..
        }
        | ResourceDescriptor::AccelerationStructureNv {
            descriptor_type, ..
        }
        | ResourceDescriptor::Tensor {
            descriptor_type, ..
        } => *descriptor_type,
    };
    match DescriptorKind::from_vulkan(descriptor_type) {
        Some(DescriptorKind::UniformBuffer | DescriptorKind::UniformBufferDynamic) => {
            (ResourceAccess::Read, access::uniform_read_detail(stages))
        }
        Some(DescriptorKind::StorageBuffer | DescriptorKind::StorageBufferDynamic) => (
            ResourceAccess::ReadWrite,
            access::storage_readwrite_detail(stages),
        ),
        Some(
            DescriptorKind::StorageImage
            | DescriptorKind::StorageTexelBuffer
            | DescriptorKind::Tensor,
        ) => (
            ResourceAccess::ReadWrite,
            access::storage_readwrite_detail(stages),
        ),
        Some(DescriptorKind::InputAttachment) => {
            (ResourceAccess::Read, access::INPUT_ATTACHMENT_READ_DETAIL)
        }
        Some(
            DescriptorKind::AccelerationStructure
            | DescriptorKind::AccelerationStructureNv
            | DescriptorKind::PartitionedAccelerationStructure,
        ) => (
            ResourceAccess::Read,
            AccessDetail::of(
                stages,
                access::bits::ACCELERATION_STRUCTURE_READ,
                access::bits::NONE,
            ),
        ),
        _ => (ResourceAccess::Read, access::sampled_read_detail(stages)),
    }
}

fn descriptor_matches(kind: BindingKind, resource: &ResourceDescriptor) -> bool {
    let descriptor_type = match resource {
        ResourceDescriptor::Buffer {
            descriptor_type, ..
        }
        | ResourceDescriptor::Image {
            descriptor_type, ..
        }
        | ResourceDescriptor::AccelerationStructure {
            descriptor_type, ..
        }
        | ResourceDescriptor::AccelerationStructureNv {
            descriptor_type, ..
        }
        | ResourceDescriptor::Tensor {
            descriptor_type, ..
        } => *descriptor_type,
    };
    let Some(descriptor) = DescriptorKind::from_vulkan(descriptor_type) else {
        return true;
    };
    match kind {
        BindingKind::UniformBuffer => matches!(
            descriptor,
            DescriptorKind::UniformBuffer | DescriptorKind::UniformBufferDynamic
        ),
        BindingKind::StorageBuffer { .. } => matches!(
            descriptor,
            DescriptorKind::StorageBuffer | DescriptorKind::StorageBufferDynamic
        ),
        BindingKind::SampledImage { .. } => matches!(
            descriptor,
            DescriptorKind::SampledImage | DescriptorKind::CombinedImageSampler
        ),
        BindingKind::StorageImage { .. } => matches!(descriptor, DescriptorKind::StorageImage),
        BindingKind::InputAttachment => matches!(descriptor, DescriptorKind::InputAttachment),
        BindingKind::Sampler { .. } => matches!(
            descriptor,
            DescriptorKind::Sampler | DescriptorKind::CombinedImageSampler
        ),
        BindingKind::AccelerationStructure => matches!(
            descriptor,
            DescriptorKind::AccelerationStructure
                | DescriptorKind::AccelerationStructureNv
                | DescriptorKind::PartitionedAccelerationStructure
        ),
        BindingKind::Tensor { .. } => matches!(descriptor, DescriptorKind::Tensor),
    }
}

fn push_resource_descriptor(
    capture: &Capture,
    resource: &ResourceDescriptor,
    access: ResourceAccess,
    detail: AccessDetail,
    edges: &mut Vec<ResourceEdge>,
) -> Result<(), crate::frame::Error> {
    match resource {
        ResourceDescriptor::Buffer {
            buffer,
            offset,
            size,
            ..
        } => {
            if buffer.is_none() {
                return Ok(());
            }
            let span =
                crate::frame::graph::descriptor_buffer_span(capture, *buffer, *offset, *size);
            edges.push(ResourceEdge::accessed_span(*buffer, access, span).detailed(detail));
        }
        ResourceDescriptor::Image {
            image, subresource, ..
        } => {
            if image.is_none() {
                return Ok(());
            }
            let span = crate::frame::graph::image_span(capture, *image, Some(*subresource));
            edges.push(ResourceEdge::accessed_span(*image, access, span).detailed(detail));
        }
        ResourceDescriptor::AccelerationStructure { structure, .. }
        | ResourceDescriptor::AccelerationStructureNv { structure, .. } => {
            if structure.is_none() {
                return Ok(());
            }
            edges.push(
                ResourceEdge::accessed_span(*structure, ResourceAccess::Read, ResourceSpan::Whole)
                    .detailed(detail),
            );
        }
        ResourceDescriptor::Tensor { tensor, .. } => {
            if tensor.is_none() {
                return Ok(());
            }
            edges.push(
                ResourceEdge::accessed_span(*tensor, access, ResourceSpan::Whole).detailed(detail),
            );
        }
    }
    Ok(())
}

fn heap_memory_offset(
    capture: &Capture,
    heap: HeapBinding,
    descriptor_offset: u64,
) -> Option<(ObjectId, u64)> {
    let entry = capture.objects.get(heap.buffer)?;
    let Object::Buffer(buffer) = &entry.object else {
        return None;
    };
    let memory = buffer.memory.memory?;
    let buffer_offset = heap.offset.checked_add(descriptor_offset)?;
    if buffer_offset < heap.offset || buffer_offset >= heap.offset.saturating_add(heap.size) {
        return None;
    }
    let memory_offset = buffer.memory.offset.checked_add(buffer_offset)?;
    Some((memory, memory_offset))
}

fn heap_memory_range(capture: &Capture, heap: HeapBinding) -> Option<(ObjectId, u64, u64)> {
    let entry = capture.objects.get(heap.buffer)?;
    let Object::Buffer(buffer) = &entry.object else {
        return None;
    };
    let memory = buffer.memory.memory?;
    let start = buffer.memory.offset.checked_add(heap.offset)?;
    let end = start.checked_add(heap.size)?;
    Some((memory, start, end))
}

fn push_whole_heap_read(
    capture: &Capture,
    heap: HeapBinding,
    stages: u64,
    edges: &mut Vec<ResourceEdge>,
    resource: bool,
) -> Result<(), crate::frame::Error> {
    if heap.buffer.is_none() || heap.size == 0 {
        return Ok(());
    }
    let span =
        crate::frame::graph::buffer_span(capture, heap.buffer, heap.offset, Some(heap.size))?;
    let detail = if resource {
        access::resource_heap_read_detail(stages)
    } else {
        access::sampler_heap_read_detail(stages)
    };
    edges.push(ResourceEdge::read_span(heap.buffer, span).detailed(detail));
    Ok(())
}

fn push_heap_range(
    capture: &Capture,
    heap: HeapBinding,
    offset: u64,
    length: u64,
    stages: u64,
    resource: bool,
    edges: &mut Vec<ResourceEdge>,
) -> Result<(), crate::frame::Error> {
    if heap.buffer.is_none() || length == 0 {
        return Ok(());
    }
    if offset.saturating_add(length) > heap.size {
        return push_whole_heap_read(capture, heap, stages, edges, resource);
    }
    let span = crate::frame::graph::buffer_span(
        capture,
        heap.buffer,
        heap.offset.saturating_add(offset),
        Some(length),
    )?;
    let detail = if resource {
        access::resource_heap_read_detail(stages)
    } else {
        access::sampler_heap_read_detail(stages)
    };
    edges.push(ResourceEdge::read_span(heap.buffer, span).detailed(detail));
    Ok(())
}

fn push_buffer_read(
    capture: &Capture,
    buffer: ObjectId,
    offset: u64,
    length: u64,
    detail: AccessDetail,
    edges: &mut Vec<ResourceEdge>,
) -> Result<(), crate::frame::Error> {
    if buffer.is_none() || length == 0 {
        return Ok(());
    }
    let span = crate::frame::graph::buffer_span(capture, buffer, offset, Some(length))?;
    edges.push(ResourceEdge::read_span(buffer, span).detailed(detail));
    Ok(())
}

fn buffer_at_address(
    capture: &Capture,
    address: u64,
    device: Option<u32>,
) -> Option<(ObjectId, u64)> {
    let mut found = None;
    for (&buffer, &base) in &capture.buffer_addresses {
        let Some(entry) = capture.objects.get(buffer) else {
            continue;
        };
        if let Some(device) = device
            && entry.device != Some(device)
        {
            continue;
        }
        let Object::Buffer(record) = &entry.object else {
            continue;
        };
        if address >= base && address < base.saturating_add(record.size) {
            if found.is_some() {
                return None;
            }
            found = Some((buffer, address - base));
        }
    }
    found
}

fn acceleration_at_address(
    capture: &Capture,
    address: u64,
    device: Option<u32>,
) -> Option<ObjectId> {
    let mut found = None;
    for entry in capture.objects.iter() {
        if let Some(device) = device
            && entry.device != Some(device)
        {
            continue;
        }
        if let Object::AccelerationStructure(structure) = &entry.object
            && structure.device_address == address
        {
            if found.is_some() {
                return None;
            }
            found = Some(entry.id);
        }
    }
    found
}

fn push_resolved_address(
    capture: &Capture,
    address: u64,
    device: Option<u32>,
    kind: BindingKind,
    write_mode: WriteMode,
    role: Option<ShaderBindingAccess>,
    stages: u64,
    edges: &mut Vec<ResourceEdge>,
) -> Result<(), crate::frame::Error> {
    if address == 0 {
        return Ok(());
    }
    if matches!(kind, BindingKind::AccelerationStructure) {
        let Some(structure) = acceleration_at_address(capture, address, device) else {
            return Ok(());
        };
        edges.push(
            ResourceEdge::accessed_span(structure, ResourceAccess::Read, ResourceSpan::Whole)
                .detailed(AccessDetail::of(
                    stages,
                    access::bits::ACCELERATION_STRUCTURE_READ,
                    access::bits::NONE,
                )),
        );
        return Ok(());
    }
    let Some((buffer, offset)) = buffer_at_address(capture, address, device) else {
        return Ok(());
    };
    let (access, detail) = kind_detail_role(kind, write_mode, role, stages);
    let span = crate::frame::graph::buffer_span(capture, buffer, offset, None)?;
    edges.push(ResourceEdge::accessed_span(buffer, access, span).detailed(detail));
    Ok(())
}

fn sbt_records(
    capture: &Capture,
    state: &DrawState,
    stage: &Stage<'_>,
    regions: Option<&[SbtRegion]>,
) -> Vec<SbtRecord> {
    let Some(regions) = regions else {
        return Vec::new();
    };
    let Some(index) = stage_region_index(stage.stage_flags) else {
        return Vec::new();
    };
    let Some(region) = regions.get(index) else {
        return Vec::new();
    };
    if region.buffer.is_none() || region.size == 0 {
        return Vec::new();
    }
    let Some(pipeline) = state.ray_tracing_pipeline else {
        return Vec::new();
    };
    let handle_size = shader_group_handle_size(capture, pipeline);
    let Some(handle_size) = handle_size else {
        return Vec::new();
    };
    let mut records = Vec::new();
    let (count, stride) = region
        .size
        .checked_div(region.stride)
        .map_or((1, region.size), |count| (count, region.stride));
    for index in 0..count {
        let Some(offset) = index
            .checked_mul(stride)
            .and_then(|shift| region.offset.checked_add(shift))
        else {
            continue;
        };
        let Some(data_offset) = offset.checked_add(u64::from(handle_size)) else {
            continue;
        };
        let data_length = stride.saturating_sub(u64::from(handle_size));
        if data_length == 0 {
            continue;
        }
        records.push(SbtRecord {
            buffer: region.buffer,
            data_offset,
            data_length,
        });
    }
    records
}

fn shader_group_handle_size(capture: &Capture, pipeline: ObjectId) -> Option<u32> {
    let ranges = capture.shader_group_handles.get(&pipeline)?;
    for (groups, data) in ranges.values() {
        if *groups != 0 && data.len().is_multiple_of(*groups as usize) {
            let size = data.len() / *groups as usize;
            if size != 0 {
                return u32::try_from(size).ok();
            }
        }
    }
    None
}

fn stage_region_index(stage_flags: u32) -> Option<usize> {
    if stage_flags & RAYGEN_STAGE != 0 {
        Some(0)
    } else if stage_flags & MISS_STAGE != 0 {
        Some(1)
    } else if stage_flags & (ANY_HIT_STAGE | CLOSEST_HIT_STAGE | INTERSECTION_STAGE) != 0 {
        Some(2)
    } else if stage_flags & CALLABLE_STAGE != 0 {
        Some(3)
    } else {
        None
    }
}
