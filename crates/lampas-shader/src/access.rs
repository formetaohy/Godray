use std::collections::{BTreeSet, HashMap};

use rspirv::dr::Instruction;
use rspirv::spirv::{Decoration, Op, StorageClass};

use crate::cooperative;
use crate::heap::HeapKind;
use crate::rewrite::{
    DecorationIndex, PreservedEdits, TypeIndex, TypeNode, id_ref, load_analysis_module,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BindingClass {
    ConstantBuffer,
    ShaderResource,
    UnorderedAccess,
    Buffer,
    Texture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Binding {
    pub class: BindingClass,
    pub space: u32,
    pub binding: u32,
}

impl Binding {
    pub const fn new(class: BindingClass, space: u32, binding: u32) -> Self {
        Self {
            class,
            space,
            binding,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BindingSpan {
    pub class: BindingClass,
    pub space: u32,
    pub lower: u32,
    pub upper: u32,
}

impl BindingSpan {
    pub const fn new(class: BindingClass, space: u32, lower: u32, upper: u32) -> Self {
        Self {
            class,
            space,
            lower,
            upper,
        }
    }

    pub const fn contains(&self, class: BindingClass, space: u32, binding: u32) -> bool {
        matches!(
            (self.class, class),
            (BindingClass::UnorderedAccess, BindingClass::UnorderedAccess)
                | (BindingClass::ConstantBuffer, BindingClass::ConstantBuffer)
                | (BindingClass::ShaderResource, BindingClass::ShaderResource)
        ) && self.space == space
            && binding >= self.lower
            && binding <= self.upper
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HeapIndex {
    pub heap: HeapKind,
    pub index: Option<u32>,
}

impl HeapIndex {
    pub const fn new(heap: HeapKind, index: Option<u32>) -> Self {
        Self { heap, index }
    }

    pub fn matches(self, heap: HeapKind, index: u32) -> bool {
        self.heap == heap && (self.index.is_none() || self.index == Some(index))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccessSet {
    pub reads: BTreeSet<Binding>,
    pub writes: BTreeSet<Binding>,
    pub read_ranges: BTreeSet<BindingSpan>,
    pub write_ranges: BTreeSet<BindingSpan>,
    pub heap_reads: BTreeSet<HeapIndex>,
    pub heap_writes: BTreeSet<HeapIndex>,
    pub complete: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct BindingAccess {
    pub read: bool,
    pub write: bool,
}

impl BindingAccess {
    pub fn from_bools(read: bool, write: bool) -> Self {
        Self { read, write }
    }

    pub fn used(self) -> bool {
        self.read || self.write
    }
}

impl AccessSet {
    pub fn complete(reads: BTreeSet<Binding>, writes: BTreeSet<Binding>) -> Self {
        Self {
            reads,
            writes,
            read_ranges: BTreeSet::new(),
            write_ranges: BTreeSet::new(),
            heap_reads: BTreeSet::new(),
            heap_writes: BTreeSet::new(),
            complete: true,
        }
    }

    pub fn unknown() -> Self {
        Self::default()
    }

    pub fn writes_binding(&self, class: BindingClass, space: u32, binding: u32) -> Option<bool> {
        if !self.complete {
            return None;
        }
        Some(
            self.writes.contains(&Binding::new(class, space, binding))
                || self
                    .write_ranges
                    .iter()
                    .any(|range| range.contains(class, space, binding)),
        )
    }

    pub fn reads_binding(&self, class: BindingClass, space: u32, binding: u32) -> Option<bool> {
        if !self.complete {
            return None;
        }
        Some(
            self.reads.contains(&Binding::new(class, space, binding))
                || self
                    .read_ranges
                    .iter()
                    .any(|range| range.contains(class, space, binding)),
        )
    }

    pub fn access(&self, class: BindingClass, space: u32, binding: u32) -> Option<BindingAccess> {
        Some(BindingAccess::from_bools(
            self.reads_binding(class, space, binding)?,
            self.writes_binding(class, space, binding)?,
        ))
    }

    pub fn any_access(&self, space: u32, binding: u32) -> Option<BindingAccess> {
        if !self.complete {
            return None;
        }
        let matches = |entry: &Binding| entry.space == space && entry.binding == binding;
        let range_matches = |range: &BindingSpan| {
            range.space == space && binding >= range.lower && binding <= range.upper
        };
        Some(BindingAccess::from_bools(
            self.reads.iter().any(matches) || self.read_ranges.iter().any(range_matches),
            self.writes.iter().any(matches) || self.write_ranges.iter().any(range_matches),
        ))
    }

    pub fn push_read_range(&mut self, range: BindingSpan) {
        self.read_ranges.insert(range);
    }

    pub fn push_write_range(&mut self, range: BindingSpan) {
        self.write_ranges.insert(range);
    }

    pub fn heap_access(&self, heap: HeapKind, index: Option<u32>) -> Option<BindingAccess> {
        if !self.complete {
            return None;
        }
        let matches = |entry: &HeapIndex| {
            entry.heap == heap
                && match (entry.index, index) {
                    (None, _) | (_, None) => true,
                    (Some(left), Some(right)) => left == right,
                }
        };
        Some(BindingAccess::from_bools(
            self.heap_reads.iter().any(matches),
            self.heap_writes.iter().any(matches),
        ))
    }
}

pub fn spirv(words: &[u32]) -> Option<AccessSet> {
    let analysis = load_analysis_module(words).ok()?;
    let module = analysis.module;
    let edits = analysis.edits;
    let types = TypeIndex::collect_preserved(&module, Some(&edits));
    let decorations = DecorationIndex::collect(&module);
    let mut variables: HashMap<u32, Binding> = HashMap::new();
    for variable in types
        .variables
        .keys()
        .chain(types.untyped_variables.keys())
        .copied()
    {
        let (Some(space), Some(binding)) = (
            decorations.lit(variable, Decoration::DescriptorSet),
            decorations.lit(variable, Decoration::Binding),
        ) else {
            continue;
        };
        let storage = types.variable_storage(variable)?;
        let pointee = types.variable_pointee(variable);
        let class = classify_variable(&types, &decorations, storage, pointee)?;
        variables.insert(variable, Binding::new(class, space, binding));
    }
    if variables.is_empty() {
        return Some(AccessSet::complete(BTreeSet::new(), BTreeSet::new()));
    }
    if module.functions.is_empty() {
        return Some(AccessSet::unknown());
    }
    let mut origins: HashMap<u32, BTreeSet<(u32, bool)>> = HashMap::new();
    for variable in variables.keys() {
        origins
            .entry(*variable)
            .or_default()
            .insert((*variable, true));
    }
    let mut function_params: HashMap<u32, Vec<u32>> = HashMap::new();
    for function in &module.functions {
        let Some(definition) = &function.def else {
            continue;
        };
        let Some(function_id) = definition.result_id else {
            continue;
        };
        let params = function
            .parameters
            .iter()
            .filter_map(|parameter| parameter.result_id)
            .collect();
        function_params.insert(function_id, params);
    }
    let mut returns: HashMap<u32, BTreeSet<(u32, bool)>> = HashMap::new();
    let mut incomplete = false;
    for _ in 0..128 {
        let mut changed = false;
        for instruction in &module.types_global_values {
            changed |= propagate(
                instruction,
                None,
                &edits,
                &function_params,
                &mut origins,
                &mut returns,
            );
        }
        for function in &module.functions {
            let function_id = function
                .def
                .as_ref()
                .and_then(|definition| definition.result_id)
                .unwrap_or(0);
            for block in &function.blocks {
                for instruction in &block.instructions {
                    changed |= propagate(
                        instruction,
                        Some(function_id),
                        &edits,
                        &function_params,
                        &mut origins,
                        &mut returns,
                    );
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut pointer_storage: HashMap<u32, StorageClass> = HashMap::new();
    for (variable, storage) in &types.variables {
        pointer_storage.insert(*variable, storage.1);
    }
    for (variable, entry) in &types.untyped_variables {
        pointer_storage.insert(*variable, entry.storage);
    }
    for instruction in module.all_inst_iter() {
        if let (Some(result), Some(result_type)) = (instruction.result_id, instruction.result_type)
            && let Some(storage) = types.pointer_storage(result_type)
        {
            pointer_storage.insert(result, storage);
        }
    }
    let mut reads = BTreeSet::new();
    let mut writes = BTreeSet::new();
    let mut instructions: Vec<&Instruction> = Vec::new();
    instructions.extend(module.types_global_values.iter());
    for function in &module.functions {
        for block in &function.blocks {
            instructions.extend(block.instructions.iter());
        }
    }
    let record = |origins: &HashMap<u32, BTreeSet<(u32, bool)>>,
                  id: u32,
                  pointer_only: bool,
                  target: &mut BTreeSet<Binding>| {
        if let Some(entries) = origins.get(&id) {
            for (variable, pointer) in entries {
                if pointer_only && !*pointer {
                    continue;
                }
                if let Some(binding) = variables.get(variable) {
                    target.insert(*binding);
                }
            }
        }
    };
    for instruction in instructions {
        let opcode = instruction.class.opcode;
        if opcode == Op::Undef
            && let Some(raw) = instruction
                .result_id
                .and_then(|result| edits.raw().instruction(result))
        {
            let (pointer_index, write) = match raw.opcode {
                crate::raw::OP_COOPERATIVE_MATRIX_LOAD_TENSOR_NV => (3usize, false),
                crate::raw::OP_COOPERATIVE_MATRIX_STORE_TENSOR_NV => (1usize, true),
                _ => (usize::MAX, false),
            };
            if pointer_index != usize::MAX
                && let Some(pointer) = raw.words.get(pointer_index).copied()
            {
                let target = if write { &mut writes } else { &mut reads };
                record(&origins, pointer, true, target);
                if origins.get(&pointer).is_none_or(BTreeSet::is_empty)
                    && pointer_storage.get(&pointer).is_some_and(|storage| {
                        matches!(
                            storage,
                            StorageClass::StorageBuffer
                                | StorageClass::Uniform
                                | StorageClass::UniformConstant
                        )
                    })
                {
                    incomplete = true;
                }
            }
        }
        match opcode {
            Op::Store => {
                if let Some(pointer) = instruction.operands.first().and_then(id_ref) {
                    record(&origins, pointer, true, &mut writes);
                    if origins.get(&pointer).is_none_or(BTreeSet::is_empty)
                        && pointer_storage.get(&pointer).is_some_and(|storage| {
                            matches!(
                                storage,
                                StorageClass::StorageBuffer
                                    | StorageClass::Uniform
                                    | StorageClass::UniformConstant
                            )
                        })
                    {
                        incomplete = true;
                    }
                }
            }
            Op::Load => {
                if let Some(pointer) = instruction.operands.first().and_then(id_ref) {
                    let has_pointer = origins
                        .get(&pointer)
                        .is_some_and(|entries| entries.iter().any(|(_, pointer)| *pointer));
                    if has_pointer {
                        record(&origins, pointer, true, &mut reads);
                    } else if pointer_storage.get(&pointer).is_some_and(|storage| {
                        matches!(storage, StorageClass::StorageBuffer | StorageClass::Uniform)
                    }) {
                        incomplete = true;
                    }
                }
            }
            Op::ImageWrite => {
                if let Some(image) = instruction.operands.first().and_then(id_ref) {
                    record(&origins, image, false, &mut writes);
                    if origins.get(&image).is_none_or(BTreeSet::is_empty) {
                        incomplete = true;
                    }
                }
            }
            Op::ImageRead
            | Op::ImageSparseRead
            | Op::ImageSampleImplicitLod
            | Op::ImageSampleExplicitLod
            | Op::ImageSampleDrefImplicitLod
            | Op::ImageSampleDrefExplicitLod
            | Op::ImageSampleProjImplicitLod
            | Op::ImageSampleProjExplicitLod
            | Op::ImageSampleProjDrefImplicitLod
            | Op::ImageSampleProjDrefExplicitLod
            | Op::ImageFetch
            | Op::ImageGather
            | Op::ImageDrefGather
            | Op::ImageSparseSampleImplicitLod
            | Op::ImageSparseSampleExplicitLod
            | Op::ImageSparseSampleDrefImplicitLod
            | Op::ImageSparseSampleDrefExplicitLod
            | Op::ImageSparseFetch
            | Op::ImageSparseGather
            | Op::ImageSparseDrefGather
            | Op::ImageQuerySizeLod
            | Op::ImageQuerySize
            | Op::ImageQueryLod
            | Op::ImageQueryLevels
            | Op::ImageQuerySamples => {
                if let Some(image) = instruction.operands.first().and_then(id_ref) {
                    record(&origins, image, false, &mut reads);
                }
            }
            opcode if ray_tracing_acceleration_operand(opcode).is_some() => {
                let index = ray_tracing_acceleration_operand(opcode).unwrap_or(0);
                if let Some(acceleration) = instruction.operands.get(index).and_then(id_ref) {
                    record(&origins, acceleration, false, &mut reads);
                    if origins.get(&acceleration).is_none_or(BTreeSet::is_empty) {
                        incomplete = true;
                    }
                }
            }
            Op::CopyMemory | Op::CopyMemorySized => {
                if let Some(target) = instruction.operands.first().and_then(id_ref) {
                    record(&origins, target, true, &mut writes);
                }
                if let Some(source) = instruction.operands.get(1).and_then(id_ref) {
                    record(&origins, source, true, &mut reads);
                }
            }
            Op::ArrayLength | Op::UntypedPrefetchKHR => {
                if let Some(pointer) = instruction.operands.first().and_then(id_ref) {
                    record(&origins, pointer, true, &mut reads);
                }
            }
            Op::UntypedArrayLengthKHR => {
                if let Some(pointer) = instruction.operands.get(1).and_then(id_ref) {
                    record(&origins, pointer, true, &mut reads);
                }
            }
            opcode if cooperative::is_memory_opcode(opcode) => {
                for operand in cooperative::memory_operands(opcode) {
                    let Some(pointer) = instruction.operands.get(operand.index).and_then(id_ref)
                    else {
                        continue;
                    };
                    let has_pointer = origins
                        .get(&pointer)
                        .is_some_and(|entries| entries.iter().any(|(_, pointer)| *pointer));
                    if has_pointer {
                        if operand.read {
                            record(&origins, pointer, true, &mut reads);
                        }
                        if operand.write {
                            record(&origins, pointer, true, &mut writes);
                        }
                    } else if pointer_storage.get(&pointer).is_some_and(|storage| {
                        matches!(
                            storage,
                            StorageClass::StorageBuffer
                                | StorageClass::Uniform
                                | StorageClass::UniformConstant
                        )
                    }) {
                        incomplete = true;
                    }
                }
            }
            opcode if is_atomic_opcode(opcode) => {
                if let Some(pointer) = instruction.operands.first().and_then(id_ref) {
                    if opcode == Op::AtomicLoad {
                        record(&origins, pointer, true, &mut reads);
                    } else {
                        record(&origins, pointer, true, &mut writes);
                    }
                    if origins.get(&pointer).is_none_or(BTreeSet::is_empty)
                        && pointer_storage.get(&pointer).is_some_and(|storage| {
                            matches!(
                                storage,
                                StorageClass::StorageBuffer
                                    | StorageClass::Uniform
                                    | StorageClass::UniformConstant
                            )
                        })
                    {
                        incomplete = true;
                    }
                }
            }
            Op::SampledImage
            | Op::AccessChain
            | Op::InBoundsAccessChain
            | Op::PtrAccessChain
            | Op::InBoundsPtrAccessChain
            | Op::UntypedAccessChainKHR
            | Op::UntypedInBoundsAccessChainKHR
            | Op::UntypedPtrAccessChainKHR
            | Op::UntypedInBoundsPtrAccessChainKHR
            | Op::CopyObject
            | Op::Bitcast
            | Op::Phi
            | Op::Select
            | Op::FunctionCall
            | Op::ReturnValue
            | Op::Return
            | Op::BufferPointerEXT
            | Op::UntypedImageTexelPointerEXT
            | Op::RawAccessChainNV
            | Op::FmaKHR
            | Op::ConstantCompositeReplicateEXT
            | Op::SpecConstantCompositeReplicateEXT
            | Op::CompositeConstructReplicateEXT
            | Op::CooperativeMatrixConvertNV
            | Op::CooperativeMatrixReduceNV
            | Op::CooperativeMatrixPerElementOpNV
            | Op::CooperativeMatrixTransposeNV
            | Op::Function
            | Op::Label
            | Op::Variable
            | Op::Image
            | Op::ImageTexelPointer
            | Op::ColorAttachmentReadEXT
            | Op::DepthAttachmentReadEXT
            | Op::StencilAttachmentReadEXT => {}
            _ => {
                for id in instruction.operands.iter().filter_map(id_ref) {
                    if origins
                        .get(&id)
                        .is_some_and(|entries| entries.iter().any(|(_, pointer)| *pointer))
                    {
                        incomplete = true;
                    }
                }
            }
        }
    }
    for instruction in module.types_global_values.iter() {
        if let Some(result) = instruction.result_id
            && let Some(result_type) = instruction.result_type
            && let Some(storage) = types.pointer_storage(result_type)
            && matches!(
                storage,
                StorageClass::StorageBuffer | StorageClass::Uniform | StorageClass::UniformConstant
            )
            && !matches!(instruction.class.opcode, Op::Variable | Op::Undef)
            && origins.get(&result).is_none_or(BTreeSet::is_empty)
        {
            incomplete = true;
        }
    }
    Some(AccessSet {
        reads,
        writes,
        read_ranges: BTreeSet::new(),
        write_ranges: BTreeSet::new(),
        heap_reads: BTreeSet::new(),
        heap_writes: BTreeSet::new(),
        complete: !incomplete,
    })
}

pub(crate) fn classify_variable(
    types: &TypeIndex,
    decorations: &DecorationIndex,
    storage: StorageClass,
    pointee: Option<u32>,
) -> Option<BindingClass> {
    match storage {
        StorageClass::StorageBuffer => Some(BindingClass::UnorderedAccess),
        StorageClass::Uniform => {
            let layout = pointee.and_then(|ty| peel_array(types, ty));
            if layout.is_some_and(|ty| decorations.has(ty, Decoration::BufferBlock)) {
                Some(BindingClass::UnorderedAccess)
            } else {
                Some(BindingClass::ConstantBuffer)
            }
        }
        StorageClass::UniformConstant => {
            let ty = peel_array(types, pointee?)?;
            match types.node(ty)? {
                TypeNode::Image { sampled, .. } => Some(if *sampled == 2 {
                    BindingClass::UnorderedAccess
                } else {
                    BindingClass::ShaderResource
                }),
                TypeNode::SampledImage { .. }
                | TypeNode::Sampler
                | TypeNode::AccelerationStructure => Some(BindingClass::ShaderResource),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(crate) fn peel_array(types: &TypeIndex, mut ty: u32) -> Option<u32> {
    for _ in 0..16 {
        match types.node(ty)? {
            TypeNode::Array { element, .. } => ty = *element,
            TypeNode::RuntimeArray { element } => ty = *element,
            _ => return Some(ty),
        }
    }
    None
}

fn add_origins(
    map: &mut HashMap<u32, BTreeSet<(u32, bool)>>,
    id: u32,
    incoming: impl IntoIterator<Item = (u32, bool)>,
) -> bool {
    let entry = map.entry(id).or_default();
    let before = entry.len();
    entry.extend(incoming);
    entry.len() != before
}

fn origins_of(origins: &HashMap<u32, BTreeSet<(u32, bool)>>, id: u32) -> Vec<(u32, bool)> {
    origins
        .get(&id)
        .map(|entries| entries.iter().copied().collect())
        .unwrap_or_default()
}

fn propagate(
    instruction: &Instruction,
    current_function: Option<u32>,
    edits: &PreservedEdits,
    function_params: &HashMap<u32, Vec<u32>>,
    origins: &mut HashMap<u32, BTreeSet<(u32, bool)>>,
    returns: &mut HashMap<u32, BTreeSet<(u32, bool)>>,
) -> bool {
    let opcode = instruction.class.opcode;
    let Some(result_id) = instruction.result_id else {
        if opcode == Op::ReturnValue
            && let Some(function) = current_function
            && let Some(value) = instruction.operands.first().and_then(id_ref)
        {
            let incoming = origins_of(origins, value);
            return add_origins(returns, function, incoming);
        }
        return false;
    };
    if opcode == Op::Undef
        && let Some(raw) = edits.raw().instruction(result_id)
    {
        let incoming: Vec<(u32, bool)> = raw
            .words
            .iter()
            .skip(3)
            .flat_map(|id| origins_of(origins, *id))
            .map(|(variable, _)| (variable, false))
            .collect();
        return add_origins(origins, result_id, incoming);
    }
    match opcode {
        Op::AccessChain
        | Op::InBoundsAccessChain
        | Op::PtrAccessChain
        | Op::InBoundsPtrAccessChain => {
            let Some(base) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let incoming = origins_of(origins, base);
            add_origins(origins, result_id, incoming)
        }
        Op::UntypedAccessChainKHR
        | Op::UntypedInBoundsAccessChainKHR
        | Op::UntypedPtrAccessChainKHR
        | Op::UntypedInBoundsPtrAccessChainKHR => {
            let Some(base) = instruction.operands.get(1).and_then(id_ref) else {
                return false;
            };
            let incoming = origins_of(origins, base);
            add_origins(origins, result_id, incoming)
        }
        Op::CopyObject
        | Op::Bitcast
        | Op::BufferPointerEXT
        | Op::RawAccessChainNV
        | Op::CompositeConstructReplicateEXT => {
            let Some(source) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let incoming = origins_of(origins, source);
            add_origins(origins, result_id, incoming)
        }
        Op::Phi => {
            let incoming: Vec<(u32, bool)> = instruction
                .operands
                .iter()
                .step_by(2)
                .filter_map(id_ref)
                .flat_map(|id| origins_of(origins, id))
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::Select => {
            let incoming: Vec<(u32, bool)> = instruction
                .operands
                .iter()
                .skip(1)
                .take(2)
                .filter_map(id_ref)
                .flat_map(|id| origins_of(origins, id))
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::Load => {
            let Some(pointer) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let incoming: Vec<(u32, bool)> = origins_of(origins, pointer)
                .into_iter()
                .map(|(variable, _)| (variable, false))
                .collect();
            add_origins(origins, result_id, incoming)
        }
        opcode if cooperative::is_load(opcode) => {
            let Some(pointer) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let incoming: Vec<(u32, bool)> = origins_of(origins, pointer)
                .into_iter()
                .map(|(variable, _)| (variable, false))
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::SampledImage => {
            let Some(image) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let incoming = origins_of(origins, image);
            add_origins(origins, result_id, incoming)
        }
        Op::UntypedImageTexelPointerEXT | Op::ImageTexelPointer => {
            let image_index = usize::from(opcode == Op::UntypedImageTexelPointerEXT) + 1;
            let Some(image) = instruction.operands.get(image_index).and_then(id_ref) else {
                return false;
            };
            let incoming: Vec<(u32, bool)> = origins_of(origins, image)
                .into_iter()
                .map(|(variable, _)| (variable, true))
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::FunctionCall => {
            let Some(function) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let mut changed = false;
            if let Some(returned) = returns.get(&function) {
                let incoming: Vec<(u32, bool)> = returned.iter().copied().collect();
                changed |= add_origins(origins, result_id, incoming);
            }
            if let Some(params) = function_params.get(&function) {
                for (index, parameter) in params.iter().enumerate() {
                    let Some(argument) = instruction.operands.get(index + 1).and_then(id_ref)
                    else {
                        continue;
                    };
                    let incoming = origins_of(origins, argument);
                    changed |= add_origins(origins, *parameter, incoming);
                }
            }
            changed
        }
        _ => false,
    }
}

fn ray_tracing_acceleration_operand(opcode: Op) -> Option<usize> {
    match opcode {
        Op::TraceRayKHR | Op::TraceNV | Op::TraceMotionNV | Op::TraceRayMotionNV => Some(0),
        Op::RayQueryInitializeKHR => Some(1),
        Op::HitObjectTraceRayEXT
        | Op::HitObjectTraceRayMotionEXT
        | Op::HitObjectTraceReorderExecuteEXT
        | Op::HitObjectTraceMotionReorderExecuteEXT
        | Op::HitObjectTraceRayNV
        | Op::HitObjectTraceRayMotionNV => Some(1),
        _ => None,
    }
}

fn commutative_atomic(opcode: Op) -> bool {
    matches!(
        opcode,
        Op::AtomicIAdd
            | Op::AtomicIIncrement
            | Op::AtomicSMin
            | Op::AtomicUMin
            | Op::AtomicSMax
            | Op::AtomicUMax
            | Op::AtomicAnd
            | Op::AtomicOr
            | Op::AtomicXor
    )
}

fn is_atomic_opcode(opcode: Op) -> bool {
    commutative_atomic(opcode)
        || matches!(
            opcode,
            Op::AtomicLoad
                | Op::AtomicStore
                | Op::AtomicExchange
                | Op::AtomicCompareExchange
                | Op::AtomicCompareExchangeWeak
                | Op::AtomicIDecrement
                | Op::AtomicISub
                | Op::AtomicFlagTestAndSet
                | Op::AtomicFlagClear
        )
}

pub fn dxbc(code: &[u8]) -> Option<AccessSet> {
    crate::dxbc::access(code)
}

pub fn dxil_ir(ir: &str) -> Option<AccessSet> {
    crate::dxil::access(ir)
}

pub fn msl(
    source: &str,
    function: &str,
    options: &crate::msl::CompileOptions,
) -> Option<AccessSet> {
    crate::msl::binding_access(source, function, options)
}

pub fn air(module: &crate::metallib::air::Module, function: &str) -> Option<AccessSet> {
    crate::metallib::air::access(module, function)
}

pub fn metallib(data: &[u8], function: &str) -> Option<AccessSet> {
    let library = crate::metallib::Library::parse(data).ok()?;
    let entry = library
        .functions
        .iter()
        .find(|entry| entry.name == function)?;
    let bitcode = entry.bitcode.as_deref()?;
    let module = crate::metallib::air::decode(bitcode).ok()?;
    air(&module, function)
}
