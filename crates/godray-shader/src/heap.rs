use std::collections::{HashMap, HashSet};

use rspirv::dr::{Instruction, Module};
use rspirv::spirv::{BuiltIn, Dim, Op, StorageClass};

use crate::access::{commutative_atomic, is_atomic_opcode};
use crate::binding::{BindingKind, WriteMode};
use crate::cooperative;
use crate::layout::LayoutType;
use crate::raw;
use crate::reflect::LayoutBuilder;
use crate::rewrite::{ConstantIndex, DecorationIndex, TypeIndex, TypeNode, id_ref, peel_array};

const MAX_FIXPOINT_ROUNDS: u32 = 128;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum HeapKind {
    Resource,
    Sampler,
}

impl HeapKind {
    pub const fn name(self) -> &'static str {
        match self {
            HeapKind::Resource => "resource",
            HeapKind::Sampler => "sampler",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeapBinding {
    pub heap: HeapKind,
    pub variable: u32,
    pub name: String,
    pub kind: BindingKind,
    pub write_mode: WriteMode,
    pub layout: Option<LayoutType>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct HeapVariable {
    heap: HeapKind,
    variable: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum KindKey {
    UniformBuffer,
    StorageBuffer,
    SampledImage {
        depth: bool,
        arrayed: bool,
        multisampled: bool,
        combined: bool,
    },
    StorageImage,
    InputAttachment,
    Sampler,
    AccelerationStructure,
    Tensor,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WriteState {
    None,
    AtomicCommutative,
    General,
}

impl WriteState {
    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::General, _) | (_, Self::General) => Self::General,
            (Self::AtomicCommutative, _) | (_, Self::AtomicCommutative) => Self::AtomicCommutative,
            (Self::None, Self::None) => Self::None,
        }
    }
}

struct Usage {
    key: KindKey,
    heap: HeapKind,
    variable: u32,
    writes: WriteState,
    comparison: bool,
    layout_type: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Origin {
    Descriptor {
        heap: HeapKind,
        variable: u32,
        ty: Option<u32>,
    },
    Buffer {
        heap: HeapKind,
        variable: u32,
        storage: StorageClass,
        data_type: Option<u32>,
    },
    ImageTexel {
        heap: HeapKind,
        variable: u32,
        image_type: Option<u32>,
    },
    Value {
        heap: HeapKind,
        variable: u32,
        ty: u32,
    },
}

impl Origin {
    fn is_pointer(self) -> bool {
        !matches!(self, Origin::Value { .. })
    }

    fn heap_variable(self) -> HeapVariable {
        let (heap, variable) = match self {
            Origin::Descriptor { heap, variable, .. }
            | Origin::Buffer { heap, variable, .. }
            | Origin::ImageTexel { heap, variable, .. }
            | Origin::Value { heap, variable, .. } => (heap, variable),
        };
        HeapVariable { heap, variable }
    }
}

struct Collector<'a> {
    module: &'a Module,
    types: &'a TypeIndex,
    constants: &'a ConstantIndex,
    origins: HashMap<u32, Vec<Origin>>,
    returns: HashMap<u32, Vec<Origin>>,
    raw: &'a raw::RawIndex,
    usage: Vec<Usage>,
    incomplete: bool,
}

pub(crate) fn collect_heap_bindings(
    module: &Module,
    types: &TypeIndex,
    names: &HashMap<u32, String>,
    member_names: &HashMap<(u32, u32), String>,
    decorations: &DecorationIndex,
    constants: &ConstantIndex,
    raw: &raw::RawIndex,
) -> (Vec<HeapBinding>, bool) {
    let heap_variables = discover_heap_variables(types, decorations);
    if heap_variables.is_empty() {
        return (Vec::new(), true);
    }
    let mut collector = Collector {
        module,
        types,
        constants,
        origins: HashMap::new(),
        returns: HashMap::new(),
        raw,
        usage: Vec::new(),
        incomplete: false,
    };
    for (variable, heap) in &heap_variables {
        collector.origins.insert(
            *variable,
            vec![Origin::Descriptor {
                heap: *heap,
                variable: *variable,
                ty: None,
            }],
        );
    }
    collector.propagate();
    collector.record_usage(&heap_variables);
    let mut bindings: Vec<HeapBinding> = collector
        .usage
        .iter()
        .map(|usage| {
            let name = names.get(&usage.variable).cloned().unwrap_or_default();
            let layout = usage.layout_type.and_then(|layout_type| {
                let mut builder =
                    LayoutBuilder::new(types, names, member_names, decorations, constants);
                builder.binding_layout(layout_type, &name)
            });
            HeapBinding {
                heap: usage.heap,
                variable: usage.variable,
                name,
                kind: usage.kind(),
                write_mode: match usage.writes {
                    WriteState::AtomicCommutative => WriteMode::AtomicCommutative,
                    WriteState::None | WriteState::General => WriteMode::General,
                },
                layout,
            }
        })
        .collect();
    bindings.sort_by_key(|binding| (binding.heap, binding.variable, kind_rank(binding.kind)));
    bindings.dedup_by_key(|binding| (binding.heap, binding.variable, kind_rank(binding.kind)));
    (bindings, !collector.incomplete)
}

impl Usage {
    fn kind(&self) -> BindingKind {
        match self.key {
            KindKey::UniformBuffer => BindingKind::UniformBuffer,
            KindKey::StorageBuffer => BindingKind::StorageBuffer {
                read_only: matches!(self.writes, WriteState::None),
            },
            KindKey::SampledImage {
                depth,
                arrayed,
                multisampled,
                combined,
            } => BindingKind::SampledImage {
                depth,
                arrayed,
                multisampled,
                combined,
            },
            KindKey::StorageImage => BindingKind::StorageImage {
                read_only: matches!(self.writes, WriteState::None),
            },
            KindKey::InputAttachment => BindingKind::InputAttachment,
            KindKey::Sampler => BindingKind::Sampler {
                comparison: self.comparison,
            },
            KindKey::AccelerationStructure => BindingKind::AccelerationStructure,
            KindKey::Tensor => BindingKind::Tensor {
                read_only: matches!(self.writes, WriteState::None),
            },
        }
    }
}

fn kind_rank(kind: BindingKind) -> u8 {
    match kind {
        BindingKind::UniformBuffer => 0,
        BindingKind::StorageBuffer { read_only: true } => 1,
        BindingKind::StorageBuffer { read_only: false } => 2,
        BindingKind::SampledImage { .. } => 3,
        BindingKind::StorageImage { read_only: true } => 4,
        BindingKind::StorageImage { read_only: false } => 5,
        BindingKind::Sampler { comparison: false } => 6,
        BindingKind::Sampler { comparison: true } => 7,
        BindingKind::AccelerationStructure => 8,
        BindingKind::Tensor { read_only: true } => 9,
        BindingKind::Tensor { read_only: false } => 10,
        BindingKind::InputAttachment => 11,
    }
}

fn discover_heap_variables(
    types: &TypeIndex,
    decorations: &DecorationIndex,
) -> Vec<(u32, HeapKind)> {
    let mut variables = Vec::new();
    let mut ids: Vec<u32> = types
        .variables
        .keys()
        .chain(types.untyped_variables.keys())
        .copied()
        .collect();
    ids.sort_unstable();
    ids.dedup();
    for variable in ids {
        let heap = match decorations.built_in(variable) {
            Some(BuiltIn::ResourceHeapEXT) => HeapKind::Resource,
            Some(BuiltIn::SamplerHeapEXT) => HeapKind::Sampler,
            _ => continue,
        };
        let Some(storage) = types.variable_storage(variable) else {
            continue;
        };
        if storage != StorageClass::UniformConstant {
            continue;
        }
        variables.push((variable, heap));
    }
    variables
}

fn add_origins(
    map: &mut HashMap<u32, Vec<Origin>>,
    id: u32,
    incoming: impl IntoIterator<Item = Origin>,
) -> bool {
    let entry = map.entry(id).or_default();
    let mut changed = false;
    for origin in incoming {
        if !entry.contains(&origin) {
            entry.push(origin);
            changed = true;
        }
    }
    changed
}

fn origins_of(origins: &HashMap<u32, Vec<Origin>>, id: u32) -> &[Origin] {
    origins.get(&id).map(Vec::as_slice).unwrap_or(&[])
}

fn id_operands(instruction: &Instruction) -> Vec<u32> {
    instruction.operands.iter().filter_map(id_ref).collect()
}

impl<'a> Collector<'a> {
    fn propagate(&mut self) {
        let mut function_params: HashMap<u32, Vec<u32>> = HashMap::new();
        for function in &self.module.functions {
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
        for _ in 0..MAX_FIXPOINT_ROUNDS {
            let mut changed = false;
            for instruction in &self.module.types_global_values {
                changed |= self.propagate_instruction(instruction, None, &function_params);
            }
            for function in &self.module.functions {
                let function_id = function
                    .def
                    .as_ref()
                    .and_then(|definition| definition.result_id)
                    .unwrap_or(0);
                for block in &function.blocks {
                    for instruction in &block.instructions {
                        changed |= self.propagate_instruction(
                            instruction,
                            Some(function_id),
                            &function_params,
                        );
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    fn propagate_instruction(
        &mut self,
        instruction: &Instruction,
        current_function: Option<u32>,
        function_params: &HashMap<u32, Vec<u32>>,
    ) -> bool {
        let opcode = instruction.class.opcode;
        let Some(result_id) = instruction.result_id else {
            if opcode == Op::ReturnValue
                && let Some(function) = current_function
                && let Some(value) = instruction.operands.first().and_then(id_ref)
            {
                let incoming: Vec<Origin> = origins_of(&self.origins, value).to_vec();
                return add_origins(&mut self.returns, function, incoming);
            }
            return false;
        };
        let result_type = instruction.result_type;
        match opcode {
            Op::Load => {
                let Some(pointer) = instruction.operands.first().and_then(id_ref) else {
                    return false;
                };
                let incoming: Vec<Origin> = origins_of(&self.origins, pointer)
                    .iter()
                    .filter_map(|origin| match *origin {
                        Origin::Descriptor { heap, variable, .. } => {
                            result_type.map(|ty| Origin::Value { heap, variable, ty })
                        }
                        _ => None,
                    })
                    .collect();
                add_origins(&mut self.origins, result_id, incoming)
            }
            Op::BufferPointerEXT => {
                let Some(buffer) = instruction.operands.first().and_then(id_ref) else {
                    return false;
                };
                let incoming: Vec<Origin> = origins_of(&self.origins, buffer)
                    .iter()
                    .filter_map(|origin| match *origin {
                        Origin::Descriptor { heap, variable, ty } => {
                            let storage =
                                ty.and_then(|ty| self.types.buffer_storage(ty))
                                    .or_else(|| {
                                        result_type.and_then(|ty| self.types.pointer_storage(ty))
                                    })?;
                            if !matches!(
                                storage,
                                StorageClass::Uniform | StorageClass::StorageBuffer
                            ) {
                                return None;
                            }
                            let data_type = result_type.and_then(|ty| self.types.pointee(ty));
                            Some(Origin::Buffer {
                                heap,
                                variable,
                                storage,
                                data_type,
                            })
                        }
                        _ => None,
                    })
                    .collect();
                add_origins(&mut self.origins, result_id, incoming)
            }
            Op::UntypedImageTexelPointerEXT => {
                let image = instruction.operands.get(1).and_then(id_ref);
                let image_type = instruction.operands.first().and_then(id_ref);
                let Some(image) = image else {
                    return false;
                };
                let incoming: Vec<Origin> = origins_of(&self.origins, image)
                    .iter()
                    .filter_map(|origin| match *origin {
                        Origin::Descriptor { heap, variable, ty } => Some(Origin::ImageTexel {
                            heap,
                            variable,
                            image_type: image_type.or(ty),
                        }),
                        _ => None,
                    })
                    .collect();
                add_origins(&mut self.origins, result_id, incoming)
            }
            Op::UntypedAccessChainKHR
            | Op::UntypedInBoundsAccessChainKHR
            | Op::UntypedPtrAccessChainKHR
            | Op::UntypedInBoundsPtrAccessChainKHR => {
                let base_type = instruction.operands.first().and_then(id_ref);
                let Some(base) = instruction.operands.get(1).and_then(id_ref) else {
                    return false;
                };
                let ptr_chain = matches!(
                    opcode,
                    Op::UntypedPtrAccessChainKHR | Op::UntypedInBoundsPtrAccessChainKHR
                );
                let indexes: Vec<u32> = instruction
                    .operands
                    .iter()
                    .skip(if ptr_chain { 3 } else { 2 })
                    .filter_map(id_ref)
                    .collect();
                let incoming = self.propagate_chain(base, base_type, &indexes);
                add_origins(&mut self.origins, result_id, incoming)
            }
            Op::AccessChain
            | Op::InBoundsAccessChain
            | Op::PtrAccessChain
            | Op::InBoundsPtrAccessChain => {
                let Some(base) = instruction.operands.first().and_then(id_ref) else {
                    return false;
                };
                let ptr_chain = matches!(opcode, Op::PtrAccessChain | Op::InBoundsPtrAccessChain);
                let indexes: Vec<u32> = instruction
                    .operands
                    .iter()
                    .skip(if ptr_chain { 2 } else { 1 })
                    .filter_map(id_ref)
                    .collect();
                let base_type = self.base_pointee_type(base);
                let incoming = self.propagate_chain(base, base_type, &indexes);
                add_origins(&mut self.origins, result_id, incoming)
            }
            Op::RawAccessChainNV => {
                let Some(base) = instruction.operands.first().and_then(id_ref) else {
                    return false;
                };
                let base_type = self.base_pointee_type(base);
                let incoming = self.propagate_chain(base, base_type, &[]);
                add_origins(&mut self.origins, result_id, incoming)
            }
            Op::CopyObject | Op::Bitcast => {
                let Some(source) = instruction.operands.first().and_then(id_ref) else {
                    return false;
                };
                let incoming: Vec<Origin> = origins_of(&self.origins, source).to_vec();
                add_origins(&mut self.origins, result_id, incoming)
            }
            Op::Phi => {
                let incoming: Vec<Origin> = instruction
                    .operands
                    .iter()
                    .step_by(2)
                    .filter_map(id_ref)
                    .flat_map(|id| origins_of(&self.origins, id).iter().copied())
                    .collect();
                add_origins(&mut self.origins, result_id, incoming)
            }
            Op::Select => {
                let incoming: Vec<Origin> = instruction
                    .operands
                    .iter()
                    .skip(1)
                    .take(2)
                    .filter_map(id_ref)
                    .flat_map(|id| origins_of(&self.origins, id).iter().copied())
                    .collect();
                add_origins(&mut self.origins, result_id, incoming)
            }
            Op::FunctionCall => {
                let function_id = instruction.operands.first().and_then(id_ref);
                if let Some(function) = function_id {
                    let returned: Vec<Origin> = self
                        .returns
                        .get(&function)
                        .map(Vec::as_slice)
                        .unwrap_or(&[])
                        .to_vec();
                    let mut changed = add_origins(&mut self.origins, result_id, returned);
                    if let Some(params) = function_params.get(&function) {
                        for (index, parameter) in params.iter().enumerate() {
                            let Some(argument) =
                                instruction.operands.get(index + 1).and_then(id_ref)
                            else {
                                continue;
                            };
                            let incoming: Vec<Origin> =
                                origins_of(&self.origins, argument).to_vec();
                            changed |= add_origins(&mut self.origins, *parameter, incoming);
                        }
                    }
                    changed
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn propagate_chain(&self, base: u32, base_type: Option<u32>, indexes: &[u32]) -> Vec<Origin> {
        let mut incoming = Vec::new();
        for origin in origins_of(&self.origins, base) {
            match *origin {
                Origin::Descriptor { heap, variable, ty } => {
                    let entry = base_type.or(ty);
                    let next =
                        entry.and_then(|ty| apply_indexes(self.types, self.constants, ty, indexes));
                    incoming.push(Origin::Descriptor {
                        heap,
                        variable,
                        ty: next,
                    });
                }
                Origin::Buffer {
                    heap,
                    variable,
                    storage,
                    data_type,
                } => {
                    let layout_type = data_type.or(base_type);
                    incoming.push(Origin::Buffer {
                        heap,
                        variable,
                        storage,
                        data_type: layout_type,
                    });
                }
                Origin::ImageTexel {
                    heap,
                    variable,
                    image_type,
                } => incoming.push(Origin::ImageTexel {
                    heap,
                    variable,
                    image_type,
                }),
                Origin::Value { .. } => {}
            }
        }
        incoming
    }

    fn base_pointee_type(&self, base: u32) -> Option<u32> {
        let mut found = None;
        for instruction in self.module.all_inst_iter() {
            if instruction.result_id == Some(base) {
                let pointer_type = instruction.result_type?;
                if let Some(pointee) = self.types.pointee(pointer_type) {
                    found = Some(pointee);
                }
                break;
            }
        }
        found
    }

    fn record_usage(&mut self, heap_variables: &[(u32, HeapKind)]) {
        let allowed_pointer_ops: HashSet<Op> = [
            Op::AccessChain,
            Op::InBoundsAccessChain,
            Op::PtrAccessChain,
            Op::InBoundsPtrAccessChain,
            Op::UntypedAccessChainKHR,
            Op::UntypedInBoundsAccessChainKHR,
            Op::UntypedPtrAccessChainKHR,
            Op::UntypedInBoundsPtrAccessChainKHR,
            Op::RawAccessChainNV,
            Op::CopyObject,
            Op::Bitcast,
            Op::Phi,
            Op::Select,
            Op::FunctionCall,
            Op::Load,
            Op::Store,
            Op::BufferPointerEXT,
            Op::UntypedImageTexelPointerEXT,
            Op::ImageWrite,
            Op::SampledImage,
            Op::CopyMemory,
            Op::CopyMemorySized,
            Op::ArrayLength,
            Op::UntypedArrayLengthKHR,
            Op::UntypedPrefetchKHR,
        ]
        .into_iter()
        .collect();
        let mut instructions: Vec<&Instruction> = Vec::new();
        instructions.extend(self.module.types_global_values.iter());
        for function in &self.module.functions {
            for block in &function.blocks {
                instructions.extend(block.instructions.iter());
            }
        }
        for instruction in instructions {
            let opcode = instruction.class.opcode;
            if opcode == Op::Undef
                && let Some(raw_instruction) = instruction
                    .result_id
                    .and_then(|result| self.raw.instruction(result))
            {
                match raw_instruction.opcode {
                    raw::OP_COOPERATIVE_MATRIX_LOAD_TENSOR_NV => {
                        if let Some(pointer) = raw_instruction.words.get(3) {
                            self.record_pointer_access(*pointer, None, WriteState::None);
                        }
                        continue;
                    }
                    raw::OP_COOPERATIVE_MATRIX_STORE_TENSOR_NV => {
                        if let Some(pointer) = raw_instruction.words.get(1) {
                            self.record_pointer_access(*pointer, None, WriteState::General);
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            if opcode != Op::Load
                && opcode != Op::BufferPointerEXT
                && opcode != Op::UntypedImageTexelPointerEXT
                && opcode != Op::ImageWrite
                && opcode != Op::SampledImage
                && !is_atomic_opcode(opcode)
                && !cooperative::is_memory_opcode(opcode)
                && !allowed_pointer_ops.contains(&opcode)
            {
                for id in id_operands(instruction) {
                    if origins_of(&self.origins, id)
                        .iter()
                        .any(|origin| origin.is_pointer())
                    {
                        self.incomplete = true;
                    }
                }
                continue;
            }
            match opcode {
                Op::Load => self.record_load(instruction),
                Op::Store => self.record_store(instruction),
                Op::BufferPointerEXT => self.record_buffer_pointer(instruction),
                Op::UntypedImageTexelPointerEXT => self.record_texel_pointer(instruction),
                Op::ImageWrite => self.record_image_write(instruction),
                Op::SampledImage => self.record_sampled_image(instruction),
                Op::CopyMemory | Op::CopyMemorySized => self.record_copy_memory(instruction),
                Op::ArrayLength => self.record_array_length(instruction),
                Op::UntypedArrayLengthKHR => self.record_untyped_array_length(instruction),
                Op::UntypedPrefetchKHR => {
                    if let Some(pointer) = instruction.operands.first().and_then(id_ref) {
                        self.record_pointer_access(pointer, None, WriteState::None);
                    }
                }
                Op::AccessChain
                | Op::InBoundsAccessChain
                | Op::PtrAccessChain
                | Op::InBoundsPtrAccessChain
                | Op::UntypedAccessChainKHR
                | Op::UntypedInBoundsAccessChainKHR
                | Op::UntypedPtrAccessChainKHR
                | Op::UntypedInBoundsPtrAccessChainKHR
                | Op::RawAccessChainNV
                | Op::CopyObject
                | Op::Bitcast
                | Op::Phi
                | Op::Select
                | Op::FunctionCall => {}
                Op::TensorReadARM | Op::TensorWriteARM | Op::TensorQuerySizeARM => {
                    if let Some(tensor) = instruction.operands.first().and_then(id_ref) {
                        let origins: Vec<Origin> = origins_of(&self.origins, tensor).to_vec();
                        for origin in origins {
                            match origin {
                                Origin::Value { heap, variable, .. } => {
                                    let usage = self.usage_mut(heap, variable, KindKey::Tensor);
                                    if instruction.class.opcode == Op::TensorWriteARM {
                                        usage.writes = usage.writes.merge(WriteState::General);
                                    }
                                }
                                Origin::Descriptor { .. } => {
                                    self.incomplete = true;
                                }
                                Origin::Buffer { .. } | Origin::ImageTexel { .. } => {}
                            }
                        }
                    }
                }
                opcode if cooperative::is_memory_opcode(opcode) => {
                    for operand in cooperative::memory_operands(opcode) {
                        if let Some(pointer) =
                            instruction.operands.get(operand.index).and_then(id_ref)
                        {
                            self.record_pointer_access(
                                pointer,
                                None,
                                if cooperative::is_accumulate(opcode) && operand.index == 0 {
                                    WriteState::AtomicCommutative
                                } else if operand.write {
                                    WriteState::General
                                } else if operand.read {
                                    WriteState::None
                                } else {
                                    continue;
                                },
                            );
                        }
                    }
                }
                opcode if is_atomic_opcode(opcode) => self.record_atomic(instruction),
                _ => {}
            }
        }
        for (variable, heap) in heap_variables {
            if self.origins.contains_key(variable)
                && !self
                    .usage
                    .iter()
                    .any(|usage| usage.heap == *heap && usage.variable == *variable)
            {
                for id in self
                    .module
                    .all_inst_iter()
                    .flat_map(id_operands)
                    .collect::<Vec<_>>()
                {
                    if origins_of(&self.origins, id).iter().any(|origin| {
                        origin.heap_variable()
                            == HeapVariable {
                                heap: *heap,
                                variable: *variable,
                            }
                    }) {
                        self.incomplete = true;
                        break;
                    }
                }
            }
        }
        let buffer_layouts: Vec<(HeapKind, u32, StorageClass, Option<u32>)> = self
            .origins
            .values()
            .flatten()
            .filter_map(|origin| match *origin {
                Origin::Buffer {
                    heap,
                    variable,
                    storage,
                    data_type,
                } => Some((heap, variable, storage, data_type)),
                _ => None,
            })
            .collect();
        for (heap, variable, storage, data_type) in buffer_layouts {
            let key = match storage {
                StorageClass::Uniform => KindKey::UniformBuffer,
                StorageClass::StorageBuffer => KindKey::StorageBuffer,
                _ => continue,
            };
            if let Some(usage) = self
                .usage
                .iter_mut()
                .find(|usage| usage.heap == heap && usage.variable == variable && usage.key == key)
                && usage.layout_type.is_none()
            {
                usage.layout_type = data_type;
            }
        }
    }

    fn usage_mut(&mut self, heap: HeapKind, variable: u32, key: KindKey) -> &mut Usage {
        if let Some(index) = self
            .usage
            .iter()
            .position(|usage| usage.heap == heap && usage.variable == variable && usage.key == key)
        {
            return &mut self.usage[index];
        }
        self.usage.push(Usage {
            key,
            heap,
            variable,
            writes: WriteState::None,
            comparison: false,
            layout_type: None,
        });
        self.usage
            .last_mut()
            .expect("usage was pushed in the previous statement")
    }

    fn record_load(&mut self, instruction: &Instruction) {
        let Some(pointer) = instruction.operands.first().and_then(id_ref) else {
            return;
        };
        let Some(result_type) = instruction.result_type else {
            return;
        };
        let origins: Vec<Origin> = origins_of(&self.origins, pointer).to_vec();
        for origin in origins {
            match origin {
                Origin::Descriptor { heap, variable, .. } => {
                    let Some(key) = kind_key_of_type(self.types, result_type) else {
                        self.incomplete = true;
                        continue;
                    };
                    self.usage_mut(heap, variable, key);
                }
                Origin::Buffer { .. } | Origin::ImageTexel { .. } => {}
                Origin::Value { .. } => self.incomplete = true,
            }
        }
    }

    fn record_store(&mut self, instruction: &Instruction) {
        let Some(pointer) = instruction.operands.first().and_then(id_ref) else {
            return;
        };
        self.record_pointer_access(pointer, None, WriteState::General);
        if let Some(object) = instruction.operands.get(1).and_then(id_ref)
            && origins_of(&self.origins, object)
                .iter()
                .any(|origin| origin.is_pointer())
        {
            self.incomplete = true;
        }
    }

    fn record_buffer_pointer(&mut self, instruction: &Instruction) {
        let Some(buffer) = instruction.operands.first().and_then(id_ref) else {
            return;
        };
        let Some(result_type) = instruction.result_type else {
            return;
        };
        let origins: Vec<Origin> = origins_of(&self.origins, buffer).to_vec();
        if origins.is_empty() {
            self.incomplete = true;
        }
        for origin in origins {
            let Origin::Descriptor { heap, variable, ty } = origin else {
                continue;
            };
            let storage = ty
                .and_then(|ty| self.types.buffer_storage(ty))
                .or_else(|| self.types.pointer_storage(result_type));
            let Some(storage) = storage else {
                self.incomplete = true;
                continue;
            };
            let key = match storage {
                StorageClass::Uniform => KindKey::UniformBuffer,
                StorageClass::StorageBuffer => KindKey::StorageBuffer,
                _ => {
                    self.incomplete = true;
                    continue;
                }
            };
            let data_type = self
                .types
                .pointee(result_type)
                .or_else(|| ty.and_then(|ty| self.types.pointee(ty)));
            let usage = self.usage_mut(heap, variable, key);
            if usage.layout_type.is_none() {
                usage.layout_type = data_type;
            }
        }
    }

    fn record_texel_pointer(&mut self, instruction: &Instruction) {
        let image_type = instruction.operands.first().and_then(id_ref);
        let Some(image) = instruction.operands.get(1).and_then(id_ref) else {
            return;
        };
        let origins: Vec<Origin> = origins_of(&self.origins, image).to_vec();
        if origins.is_empty() {
            self.incomplete = true;
        }
        for origin in origins {
            let Origin::Descriptor { heap, variable, ty } = origin else {
                continue;
            };
            let Some(image_ty) = ty.or(image_type) else {
                self.incomplete = true;
                continue;
            };
            if !matches!(self.types.node(image_ty), Some(TypeNode::Image { .. })) {
                self.incomplete = true;
                continue;
            }
            let usage = self.usage_mut(heap, variable, KindKey::StorageImage);
            usage.writes = usage.writes.merge(WriteState::General);
        }
    }

    fn record_image_write(&mut self, instruction: &Instruction) {
        let Some(image) = instruction.operands.first().and_then(id_ref) else {
            return;
        };
        let origins: Vec<Origin> = origins_of(&self.origins, image).to_vec();
        for origin in origins {
            let Origin::Value { heap, variable, ty } = origin else {
                continue;
            };
            let Some(kind) = self.types.node(ty) else {
                self.incomplete = true;
                continue;
            };
            match kind {
                TypeNode::Image { sampled, .. } if *sampled == 2 => {
                    let usage = self.usage_mut(heap, variable, KindKey::StorageImage);
                    usage.writes = usage.writes.merge(WriteState::General);
                }
                _ => self.incomplete = true,
            }
        }
    }

    fn record_sampled_image(&mut self, instruction: &Instruction) {
        let depth = instruction
            .result_type
            .and_then(|ty| self.types.node(ty))
            .and_then(|node| match node {
                TypeNode::SampledImage { image } => self.types.node(*image),
                _ => None,
            })
            .and_then(|node| match node {
                TypeNode::Image { depth, .. } => Some(*depth != 0),
                _ => None,
            })
            .unwrap_or(false);
        let Some(sampler) = instruction.operands.get(1).and_then(id_ref) else {
            return;
        };
        let origins: Vec<Origin> = origins_of(&self.origins, sampler).to_vec();
        for origin in origins {
            let Origin::Value { heap, variable, ty } = origin else {
                continue;
            };
            if !matches!(self.types.node(ty), Some(TypeNode::Sampler)) {
                continue;
            }
            let usage = self.usage_mut(heap, variable, KindKey::Sampler);
            if depth {
                usage.comparison = true;
            }
        }
    }

    fn record_copy_memory(&mut self, instruction: &Instruction) {
        if let Some(target) = instruction.operands.first().and_then(id_ref) {
            self.record_pointer_access(target, None, WriteState::General);
        }
        if let Some(source) = instruction.operands.get(1).and_then(id_ref) {
            self.record_pointer_access(source, None, WriteState::None);
        }
    }

    fn record_array_length(&mut self, instruction: &Instruction) {
        if let Some(pointer) = instruction.operands.first().and_then(id_ref) {
            self.record_pointer_access(pointer, None, WriteState::None);
        }
    }

    fn record_untyped_array_length(&mut self, instruction: &Instruction) {
        let structure = instruction.operands.first().and_then(id_ref);
        if let Some(pointer) = instruction.operands.get(1).and_then(id_ref) {
            self.record_pointer_access(pointer, structure, WriteState::None);
        }
    }

    fn record_atomic(&mut self, instruction: &Instruction) {
        let Some(pointer) = instruction.operands.first().and_then(id_ref) else {
            return;
        };
        let mode = if instruction.class.opcode == Op::AtomicLoad {
            WriteState::None
        } else if commutative_atomic(instruction.class.opcode) {
            WriteState::AtomicCommutative
        } else {
            WriteState::General
        };
        self.record_pointer_access(pointer, None, mode);
    }

    fn record_pointer_access(
        &mut self,
        pointer: u32,
        layout_hint: Option<u32>,
        writes: WriteState,
    ) {
        let origins: Vec<Origin> = origins_of(&self.origins, pointer).to_vec();
        for origin in origins {
            match origin {
                Origin::Descriptor { .. } => self.incomplete = true,
                Origin::Buffer {
                    heap,
                    variable,
                    storage,
                    data_type,
                } => {
                    let key = match storage {
                        StorageClass::Uniform => KindKey::UniformBuffer,
                        StorageClass::StorageBuffer => KindKey::StorageBuffer,
                        _ => continue,
                    };
                    let usage = self.usage_mut(heap, variable, key);
                    usage.writes = usage.writes.merge(writes);
                    if usage.layout_type.is_none() {
                        usage.layout_type = data_type.or(layout_hint);
                    }
                }
                Origin::ImageTexel {
                    heap,
                    variable,
                    image_type,
                } => {
                    if image_type.is_some() {
                        let usage = self.usage_mut(heap, variable, KindKey::StorageImage);
                        usage.writes = usage.writes.merge(writes);
                    } else {
                        self.incomplete = true;
                    }
                }
                Origin::Value { .. } => {}
            }
        }
    }
}

fn kind_key_of_type(types: &TypeIndex, type_id: u32) -> Option<KindKey> {
    match types.node(peel_array(types, type_id)?)? {
        TypeNode::Image {
            dim,
            sampled,
            depth,
            arrayed,
            multisampled,
            ..
        } => Some(if *dim == Dim::DimSubpassData {
            KindKey::InputAttachment
        } else if *sampled == 2 {
            KindKey::StorageImage
        } else {
            KindKey::SampledImage {
                depth: matches!(*depth, 1 | 2),
                arrayed: *arrayed,
                multisampled: *multisampled,
                combined: false,
            }
        }),
        TypeNode::SampledImage { image } => match types.node(peel_array(types, *image)?)? {
            TypeNode::Image {
                dim,
                sampled,
                depth,
                arrayed,
                multisampled,
                ..
            } => Some(if *dim == Dim::DimSubpassData {
                KindKey::InputAttachment
            } else if *sampled == 2 {
                KindKey::StorageImage
            } else {
                KindKey::SampledImage {
                    depth: matches!(*depth, 1 | 2),
                    arrayed: *arrayed,
                    multisampled: *multisampled,
                    combined: true,
                }
            }),
            _ => None,
        },
        TypeNode::Sampler => Some(KindKey::Sampler),
        TypeNode::AccelerationStructure => Some(KindKey::AccelerationStructure),
        TypeNode::TensorArm { .. } => Some(KindKey::Tensor),
        _ => None,
    }
}

fn apply_indexes(
    types: &TypeIndex,
    constants: &ConstantIndex,
    base_type: u32,
    indexes: &[u32],
) -> Option<u32> {
    let mut current = base_type;
    for index in indexes {
        match types.node(current)? {
            TypeNode::Array { element, .. } | TypeNode::RuntimeArray { element } => {
                current = *element;
            }
            TypeNode::Struct { members } => {
                let position = constants.u32(*index)? as usize;
                current = *members.get(position)?;
            }
            TypeNode::Vector { component, .. } => {
                current = *component;
            }
            TypeNode::Matrix { column, .. } => {
                current = *column;
            }
            _ => return None,
        }
    }
    Some(current)
}
